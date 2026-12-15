use std::collections::{HashMap, HashSet};
use std::fmt;

use crate::ir::{
    cfg::{CFG, Terminator},
    expr::{Expr, Prim},
    stmt::Stmt,
    types::Var,
};

/// A read access rooted at a variable, refined by a chain of field names.
///
/// `x` → `{root: x, segments: []}`; `x.a.b` → `{root: x, segments: [a, b]}`.
/// This is the granularity `missing-deps` matches at (TODO.md F1b): a dep
/// `[x.b]` covers a use of `x.a` only if it is a *prefix* of it, so `use(x.a)`
/// with deps `[x.b]` is (correctly) reported while `use(x.b)` with `[x.b]`
/// and `use(x.a)` with `[x]` are not.
///
/// Dynamic member access (`x[i]`) cannot name the touched element, so on the
/// *use* side the path stops at the last named handle above the index:
/// `x.a[i].b` → `{root: x, segments: [a]}` — "touches all of `x.a`", coverable
/// by a whole-`x` or whole-`x.a` dep but not by `x.a.b`. On the *dep* side such
/// an access declares nothing (see [`dep_paths`]).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct AccessPath {
    pub root: Var,
    pub segments: Vec<String>,
}

impl AccessPath {
    /// The bare-root path for a variable — `x` with no segments.
    pub fn root(root: Var) -> Self {
        Self {
            root,
            segments: Vec::new(),
        }
    }

    /// The longest path this and `other` share, or `self` when their roots
    /// differ. What to name when several reads seed or feed the same thing:
    /// the handle they have in common, not whichever one the walk saw first.
    pub fn common_prefix(&self, other: &AccessPath) -> AccessPath {
        if self.root != other.root {
            return self.clone();
        }
        let n = self
            .segments
            .iter()
            .zip(&other.segments)
            .take_while(|(a, b)| a == b)
            .count();
        AccessPath {
            root: self.root.clone(),
            segments: self.segments[..n].to_vec(),
        }
    }

    /// The `Expr` this path reads: `Var(root)` wrapped in one `FieldAccess`
    /// per segment. Lets a rule evaluate the *member actually read* through
    /// the normal expression evaluator instead of settling for the root's
    /// value.
    pub fn to_expr(&self) -> Expr {
        self.prefix_expr(self.segments.len())
    }

    /// The `Expr` for the first `n` segments — `prefix_expr(0)` is the bare
    /// root, `prefix_expr(segments.len())` the whole path.
    ///
    /// A read goes stale only if every handle it passes through can change:
    /// `bag.ref.current` reaches a *stable* ref at `bag.ref`, so the copy of
    /// `bag` a stale closure holds still reaches the same ref, and the read is
    /// current. Asking only the root or only the whole path misses that.
    pub fn prefix_expr(&self, n: usize) -> Expr {
        self.segments
            .iter()
            .take(n)
            .fold(Expr::Var(self.root.clone()), |obj, seg| Expr::FieldAccess {
                obj: Box::new(obj),
                field: seg.clone(),
            })
    }
}

impl fmt::Display for AccessPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Show the source-level name: a spliced-hook capture root may carry the
        // internal `#salt` alpha-rename marker, which must not reach the user.
        f.write_str(&crate::ir::source_name(&self.root))?;
        for seg in &self.segments {
            // An element ([`compute_free_paths_indexed`]) reads as an index.
            if seg.bytes().all(|b| b.is_ascii_digit()) {
                write!(f, "[{seg}]")?;
            } else {
                write!(f, ".{seg}")?;
            }
        }
        Ok(())
    }
}

/// Compute free variables of a CFG: variables read or assigned anywhere minus
/// variables locally declared.
pub fn compute_free_vars(cfg: &CFG) -> HashSet<Var> {
    let mut used: HashSet<Var> = HashSet::new();
    cfg.for_each_expr(&mut |e| collect_used_vars(e, &mut used));

    // A `let` binds a name; an assignment to a name the body does not
    // declare writes the enclosing scope's variable, which the body
    // captures (#258).
    let mut defined: HashSet<Var> = HashSet::new();
    for block in cfg.blocks.values() {
        for stmt in &block.stmts {
            match stmt {
                Stmt::Let { var, .. } => {
                    defined.insert(var.clone());
                }
                Stmt::Assign { var, .. } => {
                    used.insert(var.clone());
                }
                _ => {}
            }
        }
    }

    used.difference(&defined).cloned().collect()
}

/// The names `cfg` declares with a `Let` that a closure created in it before
/// may read: a function literal of a statement reads the name free, and a
/// `Let` of it can run after that statement — later in its block (the `Let`
/// the literal is the value of too), or in a block its block reaches, itself
/// through a loop (#531).
pub fn late_declared(cfg: &CFG) -> HashSet<Var> {
    let lets = |stmts: &[Stmt]| -> Vec<(usize, Var)> {
        stmts
            .iter()
            .enumerate()
            .filter_map(|(i, s)| match s {
                Stmt::Let { var, .. } => Some((i, var.clone())),
                _ => None,
            })
            .collect()
    };
    let declared: HashSet<Var> = cfg
        .blocks
        .values()
        .flat_map(|b| lets(&b.stmts).into_iter().map(|(_, v)| v))
        .collect();
    let mut late = HashSet::new();
    if declared.is_empty() {
        return late;
    }
    let succs = cfg.successor_map();
    for (id, block) in &cfg.blocks {
        let mut reads: Vec<(usize, HashSet<Var>)> = Vec::new();
        for (i, stmt) in block.stmts.iter().enumerate() {
            let mut names = HashSet::new();
            stmt.for_each_expr(&mut |e| closure_reads(e, &mut names));
            reads.push((i, names));
        }
        let mut names = HashSet::new();
        if let Terminator::Return(e, _) | Terminator::Branch { cond: e, .. } = &block.term {
            closure_reads(e, &mut names);
        }
        reads.push((block.stmts.len(), names));
        reads.retain(|(_, n)| n.iter().any(|v| declared.contains(v)));
        if reads.is_empty() {
            continue;
        }
        let mut reached: HashSet<Var> = HashSet::new();
        let mut seen = HashSet::new();
        let mut stack: Vec<_> = succs.get(id).cloned().unwrap_or_default();
        while let Some(b) = stack.pop() {
            if !seen.insert(b) {
                continue;
            }
            if let Some(block) = cfg.blocks.get(&b) {
                reached.extend(lets(&block.stmts).into_iter().map(|(_, v)| v));
            }
            stack.extend(succs.get(&b).into_iter().flatten().copied());
        }
        let own = lets(&block.stmts);
        for (at, names) in reads {
            let later =
                |v: &Var| reached.contains(v) || own.iter().any(|(i, l)| *i >= at && l == v);
            late.extend(
                names
                    .into_iter()
                    .filter(|v| declared.contains(v) && later(v)),
            );
        }
    }
    late
}

/// The names the function literals of `expr` read free.
fn closure_reads(expr: &Expr, out: &mut HashSet<Var>) {
    match expr {
        Expr::FnLit { .. } => collect_used_vars(expr, out),
        _ => expr.for_each_child(&mut |c| closure_reads(c, out)),
    }
}

/// Compute free access *paths* of a CFG (see [`AccessPath`]): every read,
/// refined to the member chain actually touched, minus locally-defined roots.
///
/// Adds the field-chain suffix so `missing-deps` can distinguish `x.a` from
/// `x.b`, and resolves the body's own renames. The root set is therefore a
/// *subset* of [`compute_free_vars`]: a name aliased but never used is a read
/// that never happens.
pub fn compute_free_paths(cfg: &CFG) -> HashSet<AccessPath> {
    compute_free_paths_pinned(cfg, &[])
}

/// [`compute_free_paths`] where a constant index names the element it reads,
/// as a field does: `t[0]` is `{root: t, segments: [0]}`, the spelling
/// [`crate::engine::setters`]' `callee_path` gives `t[1]`. What tells a
/// stored pair's value (`t[0]`) from its setter (`t[1]`, #288).
pub fn compute_free_paths_indexed(cfg: &CFG) -> HashSet<AccessPath> {
    let mut used = HashSet::new();
    collect_body_paths(
        cfg,
        &Walk {
            pinned: HashSet::new(),
            indexed: true,
        },
        &mut used,
    );
    used
}

/// How a read walk spells what it records: the deps-pinned keys it skips
/// ([`free_paths_and_pinned`]), and whether a constant index names its
/// element ([`compute_free_paths_indexed`]) or stops the path.
#[derive(Default)]
struct Walk {
    pinned: HashSet<String>,
    indexed: bool,
}

/// The body's free paths, and the subset of them the deps array already
/// **pins**: reads that occur *only* inside a sub-expression appearing
/// verbatim in `deps`.
///
/// Such a sub-expression is compared by the deps array itself — the hook is
/// recreated whenever its value changes, so the body's evaluation of it can
/// never disagree with the current one. `useCallback(() => …
/// searchParams.get("sort") …, [queryParams, searchParams.get("sort")])`
/// reads nothing undeclared.
///
/// **Verbatim is the whole of the claim.** `[JSON.stringify(o)]` does not pin
/// a bare `o`: a serialization is lossy, so `o` can move while the dep stands
/// still, and crediting it would be a false negative.
///
/// The two sets are returned apart because they answer different questions.
/// *This* hook cannot go stale on a pinned read; a **consumer** of the value
/// this hook produces still holds one, so the capture set it reasons about is
/// the full `free_paths`.
pub fn free_paths_and_pinned(
    cfg: &CFG,
    deps: &[Expr],
) -> (HashSet<AccessPath>, HashSet<AccessPath>) {
    let all = compute_free_paths(cfg);
    if deps.iter().filter_map(pure_key).next().is_none() {
        return (all, HashSet::new());
    }
    let unpinned = compute_free_paths_pinned(cfg, deps);
    let pinned = all.difference(&unpinned).cloned().collect();
    (all, pinned)
}

fn compute_free_paths_pinned(cfg: &CFG, pinned: &[Expr]) -> HashSet<AccessPath> {
    let walk = Walk {
        pinned: pinned.iter().filter_map(pure_key).collect(),
        indexed: false,
    };
    let mut used: HashSet<AccessPath> = HashSet::new();
    collect_body_paths(cfg, &walk, &mut used);
    used
}

/// Every path a body reads, resolved against its own local names: an aliasing
/// `let` is skipped (a rename is not a read), paths rooted at an alias are
/// rewritten to what it names, and what is still rooted at a name this body
/// binds is dropped — bound, not free.
///
/// One function for the body and for every nested `FnLit`, because a closure
/// renames things exactly as its enclosing body does.
///
/// Two things that look like reads are not walked. An aliasing `let`
/// (`const c = x.a`) renames a read rather than performing one, and recording
/// the whole of `x.a` there would drown the members the body touches through
/// `c`. The nullish test of an optional chain link (`chain_link`) is part of
/// reading the chain: its operand `a` is the receiver the link reads right
/// after, so `a?.b?.()` reads `a.b` — what a `[a?.b]` dep covers — and not
/// the bare `a` (#301).
fn collect_body_paths(cfg: &CFG, walk: &Walk, out: &mut HashSet<AccessPath>) {
    let aliases = local_aliases(cfg, walk.indexed);
    let mut used: HashSet<AccessPath> = HashSet::new();
    for block in cfg.blocks.values() {
        for stmt in &block.stmts {
            if !matches!(stmt, Stmt::Let { var, .. } if aliases.contains_key(var)) {
                stmt.for_each_expr(&mut |e| collect_paths(e, walk, &mut used));
            }
        }
        match &block.term {
            Terminator::Branch {
                chain_link: true, ..
            } => {}
            Terminator::Return(e, _) | Terminator::Branch { cond: e, .. } => {
                collect_paths(e, walk, &mut used)
            }
            Terminator::Jump(_) | Terminator::Unreachable => {}
        }
    }
    resolve_aliases(&aliases, &mut used);
    subtract_local_definitions(cfg, &mut used);
    out.extend(used);
}

/// Names this body declares exactly once, as a rename of a member chain:
/// `const condition = performanceCondition`. Nothing else qualifies — a name
/// bound twice is not a rename, and a right-hand side that is anything but a
/// plain chain (a call, an index, an object literal) is a computation whose
/// reads have to be recorded where they happen.
fn local_aliases(cfg: &CFG, indexed: bool) -> HashMap<Var, AccessPath> {
    let mut counts: HashMap<&Var, usize> = HashMap::new();
    let mut candidates: HashMap<Var, AccessPath> = HashMap::new();
    for block in cfg.blocks.values() {
        for stmt in &block.stmts {
            let (Stmt::Let { var, rhs, .. } | Stmt::Assign { var, rhs, .. }) = stmt else {
                continue;
            };
            *counts.entry(var).or_default() += 1;
            if !matches!(stmt, Stmt::Let { .. }) {
                continue;
            }
            let mut side = Vec::new();
            // `!opaque` already implies `side` is empty (only a dynamic index
            // pushes one), but the walk skips this statement wholesale, so an
            // off-chain sub-expression here would be a read lost outright.
            if let Some((root, segments, false)) = extract_path(rhs, &mut side, indexed)
                && side.is_empty()
            {
                candidates.insert(var.clone(), AccessPath { root, segments });
            }
        }
    }
    candidates.retain(|v, _| counts.get(v) == Some(&1));
    candidates
}

/// Rewrite every path rooted at a local alias to the path it renames,
/// `condition.attribute` → `performanceCondition.attribute`, repeatedly for a
/// chain of them. The bound only stops a cycle; a real chain is one or two.
fn resolve_aliases(aliases: &HashMap<Var, AccessPath>, used: &mut HashSet<AccessPath>) {
    if aliases.is_empty() {
        return;
    }
    *used = used
        .drain()
        .map(|mut p| {
            for _ in 0..MAX_ALIAS_HOPS {
                let Some(target) = aliases.get(&p.root) else {
                    break;
                };
                let mut segments = target.segments.clone();
                segments.append(&mut p.segments);
                p = AccessPath {
                    root: target.root.clone(),
                    segments,
                };
            }
            p
        })
        .collect();
}

/// `used`, paths a function created in `body` reads, each rooted at the name
/// it renames there: `s` is `x.a` under `const s = x.a`.
pub fn through_aliases(used: HashSet<AccessPath>, body: &CFG) -> HashSet<AccessPath> {
    let mut used = used;
    resolve_aliases(&local_aliases(body, true), &mut used);
    used
}

/// Alias hops the rewrite will follow. A real chain is one or two; the bound
/// only stops a cycle, and a path left rooted at a local is dropped anyway.
const MAX_ALIAS_HOPS: usize = 8;

/// Drop the paths rooted at a name this body binds: locally-defined roots are
/// bound, not free (matches [`compute_free_vars`]).
fn subtract_local_definitions(cfg: &CFG, used: &mut HashSet<AccessPath>) {
    let mut defined: HashSet<Var> = HashSet::new();
    for block in cfg.blocks.values() {
        for stmt in &block.stmts {
            if let Stmt::Let { var, .. } | Stmt::Assign { var, .. } = stmt {
                defined.insert(var.clone());
            }
        }
    }
    used.retain(|p| !defined.contains(&p.root));
}

/// Access paths *declared* by a deps array. A dep with a dynamic index
/// (`x[i]`) declares nothing coverable — we can't prove which element it
/// pins — so it is dropped (leaning to a false positive, never a negative).
/// Non-variable deps (literals, calls) yield no path.
pub fn dep_paths(deps: &[Expr]) -> Vec<AccessPath> {
    declared_paths(deps, false)
}

/// [`dep_paths`] where a constant index names its element (`[t[0]]`
/// declares `t.0`), the reading of [`compute_free_paths_indexed`].
pub fn dep_paths_indexed(deps: &[Expr]) -> Vec<AccessPath> {
    declared_paths(deps, true)
}

fn declared_paths(deps: &[Expr], indexed: bool) -> Vec<AccessPath> {
    deps.iter()
        .filter_map(|e| {
            let mut side = Vec::new();
            match extract_path(e, &mut side, indexed) {
                Some((root, segments, opaque)) if !opaque => Some(AccessPath { root, segments }),
                _ => None,
            }
        })
        .collect()
}

/// A used path is covered when some declared path is a *prefix* of it:
/// `[x]` covers `x.a`, `[x.a]` covers `x.a` and `x.a.b`, but `[x.b]` covers
/// neither `x.a` nor whole `x`.
pub fn path_covered(used: &AccessPath, declared: &[AccessPath]) -> bool {
    declared.iter().any(|d| {
        d.root == used.root
            && d.segments.len() <= used.segments.len()
            && used.segments[..d.segments.len()] == d.segments[..]
    })
}

/// Extract the maximal member chain rooted at a variable, pushing any
/// off-chain sub-expressions (index expressions, non-variable bases) into
/// `side` for the caller to recurse into. Returns `(root, segments, opaque)`
/// where `opaque` marks a dynamic index encountered in the chain (segments
/// are then meaningless — collapsed to the bare root).
fn extract_path<'e>(
    e: &'e Expr,
    side: &mut Vec<&'e Expr>,
    indexed: bool,
) -> Option<(Var, Vec<String>, bool)> {
    match e {
        Expr::Var(v) => Some((v.clone(), Vec::new(), false)),
        Expr::TSAnnotated(inner) => extract_path(inner, side, indexed),
        Expr::FieldAccess { obj, field } => {
            extract_path(obj, side, indexed).map(|(root, mut segs, opaque)| {
                if !opaque {
                    segs.push(field.clone());
                }
                (root, segs, opaque)
            })
        }
        // A constant index names its element, when the walk asks for it.
        Expr::IndexAccess { arr, idx } if indexed && const_index(idx).is_some() => {
            let i = const_index(idx)?;
            extract_path(arr, side, indexed).map(|(root, mut segs, opaque)| {
                if !opaque {
                    segs.push(i.to_string());
                }
                (root, segs, opaque)
            })
        }
        Expr::IndexAccess { arr, idx } => {
            side.push(idx);
            // The chain *above* the index is still named. `theme.snackBar[v].color`
            // reads an unknown member of `theme.snackBar`, so that prefix is the
            // handle the read passes through, and a `[theme.snackBar]` dep covers
            // it exactly as `[x.a]` already covers `x.a.b`. Only the segments
            // *below* the index are lost — `opaque` stops the caller pushing more.
            extract_path(arr, side, indexed).map(|(root, segs, _)| (root, segs, true))
        }
        other => {
            side.push(other);
            None
        }
    }
}

/// The element a constant, non-negative index names.
fn const_index(idx: &Expr) -> Option<i32> {
    match idx.peel_ts() {
        Expr::Lit(Prim::Int(i)) if *i >= 0 => Some(*i),
        _ => None,
    }
}

/// Collect the access paths read by a single expression (the per-`Expr`
/// kernel of [`compute_free_paths`]; no local-definition subtraction).
pub fn collect_used_paths(expr: &Expr, out: &mut HashSet<AccessPath>) {
    collect_paths(expr, &Walk::default(), out);
}

/// The kernel of [`collect_used_paths`], carrying the set of deps-pinned
/// canonical keys down the walk — into nested closures too, since a read is
/// pinned wherever in the body it sits.
fn collect_paths(expr: &Expr, walk: &Walk, out: &mut HashSet<AccessPath>) {
    if !walk.pinned.is_empty() && pure_key(expr).is_some_and(|k| walk.pinned.contains(&k)) {
        return;
    }
    match expr {
        // Member chains are read whole by `extract_path` (which peels
        // TSAnnotated and records the maximal chain), recursing only into the
        // off-chain sub-exprs it collects — never a generic child descent.
        Expr::Var(_) | Expr::FieldAccess { .. } | Expr::IndexAccess { .. } => {
            let mut side = Vec::new();
            if let Some((root, segments, _)) = extract_path(expr, &mut side, walk.indexed) {
                out.insert(AccessPath { root, segments });
            }
            for s in side {
                collect_paths(s, walk, out);
            }
        }
        // `for_each_child` does not cross `FnLit`; the capture set is the
        // body's free paths minus the lambda's own params (shadowing).
        Expr::FnLit {
            params, body_cfg, ..
        } => {
            let mut inner: HashSet<AccessPath> = HashSet::new();
            collect_body_paths(body_cfg, walk, &mut inner);
            out.extend(inner.into_iter().filter(|p| !params.contains(&p.root)));
        }
        // Everything else: structural descent via the canonical child walker.
        _ => expr.for_each_child(&mut |c| collect_paths(c, walk, out)),
    }
}

/// A canonical spelling of a *pure read* — variables, member chains, operators
/// and calls over them. `None` for anything whose value is a fresh allocation
/// or a body no spelling can compare (`FnLit`, object/array literals, JSX,
/// hook markers): those are never the same read twice.
fn pure_key(e: &Expr) -> Option<String> {
    canonical_key(e, true)
}

/// A canonical spelling of a *call-free* pure read: variables, member chains,
/// literals and the operators over them, and `None` for anything containing a
/// call or a fresh allocation.
///
/// A claim of the form "these two spellings denote the same value" may not
/// cross a call — a call is not guaranteed to return the same thing twice, not
/// even twice within one render. Deps *pinning* can cross one because there
/// React's own `Object.is` on the dep value does the comparing; a claim the
/// analyzer makes on its own cannot.
pub fn call_free_key(e: &Expr) -> Option<String> {
    canonical_key(e, false)
}

fn canonical_key(e: &Expr, calls: bool) -> Option<String> {
    Some(match e.peel_ts() {
        Expr::Lit(p) => format!("#{p:?}"),
        Expr::Var(v) => v.clone(),
        Expr::FieldAccess { obj, field } => format!("{}.{field}", canonical_key(obj, calls)?),
        Expr::IndexAccess { arr, idx } => format!(
            "{}[{}]",
            canonical_key(arr, calls)?,
            canonical_key(idx, calls)?
        ),
        Expr::UnaryOp { op, arg } => format!("{op:?}({})", canonical_key(arg, calls)?),
        Expr::BinOp { op, lhs, rhs } => format!(
            "({} {op:?} {})",
            canonical_key(lhs, calls)?,
            canonical_key(rhs, calls)?
        ),
        Expr::Call { fn_, args, .. } if calls => {
            let mut s = format!("{}(", canonical_key(fn_, calls)?);
            for a in args {
                s.push_str(&canonical_key(a, calls)?);
                s.push(',');
            }
            s.push(')');
            s
        }
        _ => return None,
    })
}

pub fn collect_used_vars(expr: &Expr, out: &mut HashSet<Var>) {
    match expr {
        Expr::Var(v) => {
            out.insert(v.clone());
        }
        // `for_each_child` does not cross `FnLit`; the lambda's own params
        // shadow outer bindings (`(open) => !open` reads no outer `open`).
        Expr::FnLit {
            params, body_cfg, ..
        } => {
            let mut inner = compute_free_vars(body_cfg);
            for p in params {
                inner.remove(p);
            }
            out.extend(inner);
        }
        // Everything else (incl. member chains — every base is read here):
        // structural descent via the canonical child walker.
        _ => expr.for_each_child(&mut |c| collect_used_vars(c, out)),
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::cfg::{CFG, Terminator};
    use crate::ir::expr::Prim;
    use crate::ir::types::ExprId;

    use std::sync::Arc;

    fn single_return_cfg(expr: Expr) -> CFG {
        crate::test_support::single_block_cfg_term(vec![], Terminator::Return(expr, None))
    }

    fn lambda(params: &[&str], body: Expr) -> Expr {
        Expr::FnLit {
            id: ExprId(0),
            params: params.iter().map(|p| p.to_string()).collect(),
            body_cfg: Arc::new(single_return_cfg(body)),
        }
    }

    fn path(root: &str, segs: &[&str]) -> AccessPath {
        AccessPath {
            root: root.to_string(),
            segments: segs.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn field(obj: Expr, name: &str) -> Expr {
        Expr::FieldAccess {
            obj: Box::new(obj),
            field: name.to_string(),
        }
    }

    #[test]
    fn dep_paths_keep_member_chains() {
        // [memo.content] declares memo.content, not whole memo.
        let deps = vec![field(Expr::Var("memo".to_string()), "content")];
        assert_eq!(dep_paths(&deps), vec![path("memo", &["content"])]);
        // [memo.a.b]
        let deps = vec![field(field(Expr::Var("memo".to_string()), "a"), "b")];
        assert_eq!(dep_paths(&deps), vec![path("memo", &["a", "b"])]);
        // [memo] whole var
        assert_eq!(
            dep_paths(&[Expr::Var("memo".to_string())]),
            vec![path("memo", &[])]
        );
    }

    #[test]
    fn dep_paths_drop_dynamic_index_and_non_vars() {
        // [x[i]] — dynamic element, declares nothing coverable.
        let deps = vec![Expr::IndexAccess {
            arr: Box::new(Expr::Var("x".to_string())),
            idx: Box::new(Expr::Var("i".to_string())),
        }];
        assert!(dep_paths(&deps).is_empty());
        // literals / calls
        assert!(dep_paths(&[Expr::Lit(Prim::Int(1))]).is_empty());
        assert!(
            dep_paths(&[Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::Var("f".to_string())),
                args: vec![],
            }])
            .is_empty()
        );
    }

    #[test]
    fn coverage_is_prefix_based() {
        let decl = vec![path("x", &["a"])];
        assert!(path_covered(&path("x", &["a"]), &decl), "exact");
        assert!(
            path_covered(&path("x", &["a", "b"]), &decl),
            "x.a covers x.a.b"
        );
        assert!(
            !path_covered(&path("x", &["b"]), &decl),
            "x.a does not cover x.b"
        );
        assert!(
            !path_covered(&path("x", &[]), &decl),
            "x.a does not cover whole x"
        );
        // whole-var dep covers any field.
        let whole = vec![path("x", &[])];
        assert!(path_covered(&path("x", &["a"]), &whole));
        assert!(path_covered(&path("x", &[]), &whole));
        // different root never covers.
        assert!(!path_covered(&path("y", &["a"]), &decl));
    }

    #[test]
    fn free_paths_record_member_chain_not_root() {
        // return x.a.b  →  free path x.a.b
        let cfg = single_return_cfg(field(field(Expr::Var("x".to_string()), "a"), "b"));
        let free = compute_free_paths(&cfg);
        assert_eq!(free.len(), 1);
        assert!(free.contains(&path("x", &["a", "b"])));
    }

    #[test]
    fn free_paths_dynamic_index_collapses_to_root() {
        // return x[i].a  →  uses whole x (opaque) AND i
        let cfg = single_return_cfg(field(
            Expr::IndexAccess {
                arr: Box::new(Expr::Var("x".to_string())),
                idx: Box::new(Expr::Var("i".to_string())),
            },
            "a",
        ));
        let free = compute_free_paths(&cfg);
        assert!(
            free.contains(&path("x", &[])),
            "x[i].a touches all of x: {free:?}"
        );
        assert!(
            free.contains(&path("i", &[])),
            "index var is used: {free:?}"
        );
    }

    #[test]
    fn free_paths_dynamic_index_keeps_the_named_prefix() {
        // return theme.snackBar[v].color  →  reads all of theme.snackBar (the
        // last named handle above the index) AND v — not the whole theme.
        let cfg = single_return_cfg(field(
            Expr::IndexAccess {
                arr: Box::new(field(Expr::Var("theme".to_string()), "snackBar")),
                idx: Box::new(Expr::Var("v".to_string())),
            },
            "color",
        ));
        let free = compute_free_paths(&cfg);
        assert!(
            free.contains(&path("theme", &["snackBar"])),
            "the prefix above the index survives: {free:?}"
        );
        assert!(
            !free.contains(&path("theme", &[])),
            "and it is not widened back to the root: {free:?}"
        );
        assert!(
            free.contains(&path("v", &[])),
            "index var is used: {free:?}"
        );
    }

    #[test]
    fn lambda_param_shadows_outer_binding() {
        // (open) => !open : `open` is bound by the param, not free.
        let cfg = single_return_cfg(lambda(
            &["open"],
            Expr::UnaryOp {
                op: crate::ir::expr::UnaryOp::Not,
                arg: Box::new(Expr::Var("open".to_string())),
            },
        ));
        assert!(compute_free_vars(&cfg).is_empty());
    }

    #[test]
    fn non_shadowed_capture_stays_free() {
        // (x) => !open : `open` captured from outside.
        let cfg = single_return_cfg(lambda(
            &["x"],
            Expr::UnaryOp {
                op: crate::ir::expr::UnaryOp::Not,
                arg: Box::new(Expr::Var("open".to_string())),
            },
        ));
        let free = compute_free_vars(&cfg);
        assert!(free.contains("open"));
    }

    #[test]
    fn shadowing_is_per_lambda_not_global() {
        // f((open) => open, () => open) : second lambda's `open` is free.
        let call = Expr::Call {
            id: crate::ir::expr::SYNTHETIC_CALL,
            fn_: Box::new(Expr::Var("f".to_string())),
            args: vec![
                lambda(&["open"], Expr::Var("open".to_string())),
                lambda(&[], Expr::Var("open".to_string())),
            ],
        };
        let cfg = single_return_cfg(call);
        let free = compute_free_vars(&cfg);
        assert!(
            free.contains("open"),
            "unshadowed sibling use must stay free"
        );
    }

    #[test]
    fn param_of_inner_lambda_does_not_leak() {
        // outer body also uses `open` directly → free despite inner shadowing.
        let cfg = crate::test_support::single_block_cfg(vec![
            crate::ir::stmt::Stmt::ExprStmt(Expr::Var("open".to_string()), None),
            crate::ir::stmt::Stmt::ExprStmt(lambda(&["open"], Expr::Var("open".to_string())), None),
        ]);
        assert!(compute_free_vars(&cfg).contains("open"));
    }

    #[test]
    fn an_assigned_name_is_captured_a_declared_one_is_not() {
        // `ready = true; let own = 1; own = 2;` : the body writes the
        // enclosing `ready` and declares `own` (#258).
        use crate::ir::{expr::Prim, stmt::Stmt};
        let cfg = crate::test_support::single_block_cfg(vec![
            Stmt::Assign {
                var: "ready".to_string(),
                rhs: Expr::Lit(Prim::Bool(true)),
                span: None,
            },
            Stmt::Let {
                var: "own".to_string(),
                rhs: Expr::Lit(Prim::Int(1)),
                span: None,
            },
            Stmt::Assign {
                var: "own".to_string(),
                rhs: Expr::Lit(Prim::Int(2)),
                span: None,
            },
        ]);
        let free = compute_free_vars(&cfg);
        assert!(free.contains("ready"), "{free:?}");
        assert!(!free.contains("own"), "{free:?}");
    }

    #[test]
    fn a_declaration_after_a_closure_reading_it_is_late() {
        // `const cb = () => x; const x = 1; const y = 2; const r = () => y;`
        use crate::ir::stmt::Stmt;
        let let_ = |var: &str, rhs: Expr| Stmt::Let {
            var: var.to_string(),
            rhs,
            span: None,
        };
        let cfg = crate::test_support::single_block_cfg(vec![
            let_("cb", lambda(&[], Expr::Var("x".to_string()))),
            let_("x", Expr::Lit(Prim::Int(1))),
            let_("y", Expr::Lit(Prim::Int(2))),
            let_("r", lambda(&[], Expr::Var("y".to_string()))),
        ]);
        assert_eq!(late_declared(&cfg), HashSet::from(["x".to_string()]));
    }

    #[test]
    fn a_closure_reads_its_own_binding_late() {
        // `const tick = () => tick();`: the `Let` runs after the literal.
        use crate::ir::stmt::Stmt;
        let call = Expr::Call {
            id: crate::ir::expr::SYNTHETIC_CALL,
            fn_: Box::new(Expr::Var("tick".to_string())),
            args: vec![],
        };
        let cfg = crate::test_support::single_block_cfg(vec![Stmt::Let {
            var: "tick".to_string(),
            rhs: lambda(&[], call),
            span: None,
        }]);
        assert_eq!(late_declared(&cfg), HashSet::from(["tick".to_string()]));
    }
}
