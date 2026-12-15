use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::cfg_builder::ExprIds;
use super::import_resolution::{HookOrigin, ReceiverOrigin};
use crate::ir::{
    cfg::{BasicBlock, CFG, Terminator},
    expr::{BinOp, Expr, MarkerVal, Prim, UnaryOp},
    hooks::{Arity, DepsArg, HookCallee, HookEntry, HookProvenance},
    source_range::SourceRange,
    stmt::{MemberKey, Stmt},
    types::{BlockId, ExprId, HookLabel, Var},
};

// ── Subscription extraction (addEventListener in effect bodies) ───────────────

/// Scan every effect body for `addEventListener(str, FnLit)` and append a
/// `HookEntry::Handler` for each. Variable callbacks / dynamic names skipped.
pub fn extract_subscriptions(hooks: &mut Vec<HookEntry>, next_label: &mut HookLabel) {
    let mut new_handlers: Vec<HookEntry> = Vec::new();
    for hook in hooks.iter() {
        if let HookEntry::Effect { body_cfg, .. } = hook {
            collect_subscriptions_in_cfg(body_cfg, &mut new_handlers, next_label);
        }
    }
    hooks.extend(new_handlers);
}

fn collect_subscriptions_in_cfg(cfg: &CFG, out: &mut Vec<HookEntry>, next_label: &mut HookLabel) {
    for block in cfg.blocks.values() {
        for stmt in &block.stmts {
            let (expr, span) = match stmt {
                Stmt::Let { rhs, span, .. } => (rhs, *span),
                Stmt::Assign { rhs, span, .. } => (rhs, *span),
                Stmt::MemberWrite { rhs, span, .. } => (rhs, *span),
                Stmt::ExprStmt(e, span) => (e, *span),
            };
            collect_subscriptions_in_expr(expr, span, out, next_label);
        }
        // Terminator::Return not scanned addEventListener is never a return expr.
    }
}

fn collect_subscriptions_in_expr(
    expr: &Expr,
    stmt_span: Option<SourceRange>,
    out: &mut Vec<HookEntry>,
    next_label: &mut HookLabel,
) {
    // `target.addEventListener("event", handlerFn)` in an effect body registers
    // a subscription → emit a Handler. Recurse into the receiver and any extra
    // args, but NOT arg[1] (the handler FnLit — extracted as the Handler's CFG).
    if let Some((event_name, params, body_cfg)) = expr.subscription_listener() {
        let Expr::Call { fn_, args, .. } = expr else {
            unreachable!("subscription_listener only matches calls")
        };
        let label = *next_label;
        *next_label += 1;
        out.push(HookEntry::Handler {
            label,
            event: event_name.to_string(),
            body_cfg: (**body_cfg).clone(),
            params: params.to_vec(),
            span: stmt_span,
            dom_event: false,
            element: None,
        });
        collect_subscriptions_in_expr(fn_, stmt_span, out, next_label);
        for arg in args.iter().skip(2) {
            collect_subscriptions_in_expr(arg, stmt_span, out, next_label);
        }
        return;
    }
    // Any other expression: descend structurally via the canonical exhaustive
    // visitor. Delegating to `for_each_child` (instead of a hand-rolled match
    // ending in `_ => {}`) means a new `Expr` variant is descended automatically
    // rather than silently dropping a subscription nested inside it (Thème 6 FN);
    // it also reaches `NativeElem`/`CompApp` args, which the old catch-all
    // skipped. `for_each_child` does not cross `FnLit` bodies — correct, they are
    // separate effect/handler scopes.
    expr.for_each_child(&mut |child| {
        collect_subscriptions_in_expr(child, stmt_span, out, next_label)
    });
}

// ── Handler extraction ────────────────────────────────────────────────────────

/// Scan `cfg` for callback props and append each as `HookEntry::Handler`,
/// so their setter writes join the fixpoint (handlers run 0..N times —
/// under-approximating them is an FN class, TODO.md F4).
///
/// Reachability is decided by ESCAPE, not by prop name:
/// - native elements: `on*` events and `ref` (the only native props React
///   invokes);
/// - components: ANY function-valued prop (`onToggle`, `ref`, render props,
///   `action={cb}` — the child may invoke whatever it receives);
/// - values resolve through `handler_body`: inline `FnLit`, a var bound to
///   an `FnLit`, or a `useCallback` (`CallbackVal` — body from its hook
///   entry); JSX inside render-helper closures is scanned too.
///
/// Bare setters as props (`onOpenChange={setOpen}`) are handled by the
/// engine instead (unknown-child havoc in `eval_comp_app`): only the engine
/// knows whether the receiver is analyzable.
pub fn extract_handlers(cfg: &CFG, hooks: &mut Vec<HookEntry>, next_label: &mut HookLabel) {
    // Pre-pass: resolvable handler bodies by variable name.
    // `let cb = () => …` and `let cb = useCallback(…)` (rewritten to
    // `CallbackVal(l)` by extract_hooks, which runs before us).
    let callback_bodies: HashMap<HookLabel, Handler> = hooks
        .iter()
        .filter_map(|h| match h {
            HookEntry::Callback {
                label,
                body_cfg,
                params,
                ..
            } => Some((*label, (params.clone(), body_cfg.clone()))),
            _ => None,
        })
        .collect();
    let var_bodies = bound_handlers(cfg, |rhs| match rhs {
        Expr::FnLit {
            params, body_cfg, ..
        } => Some((params.clone(), (**body_cfg).clone())),
        Expr::CallbackVal(l) => callback_bodies.get(l).cloned(),
        // Bare setters (`onOpenChange={setOpen}`) are NOT handled here:
        // whether the receiver may call them with arbitrary args depends on
        // whether the child is analyzable, which only the engine knows (see
        // eval_comp_app's unknown-child havoc). Synthesizing a ⊤-write at
        // lowering time would clobber the precise inter-component analysis
        // of known children (e.g. `onChange={setN}` between two analyzed
        // components).
        _ => None,
    });

    let mut found: Vec<HookEntry> = Vec::new();
    cfg.for_each_expr(&mut |e| collect_handlers_in_expr(e, &var_bodies, &mut found, next_label));
    hooks.extend(found);
}

/// React's calls of the `ref`s of the host elements `cfg` and the bodies of
/// `hooks` build, each a layout effect of the component (#412).
///
/// react-dom 19.3.1 (`cjs/react-dom-client.development.js`): a host fiber's
/// `ref` is its element's `ref` prop (`coerceRef`, l. 6451); `markRef`
/// (l. 10518) flags it when the element mounts or the prop is not the last
/// commit's (`current.ref !== ref`); that commit then detaches the old one
/// in the mutation phase (`safelyDetachRef`, l. 14022: the cleanup it
/// returned, else `ref(null)`) and attaches the new one in the layout phase
/// (`commitAttachRef`, l. 13962: `refCleanup = ref(instance)`, the DOM node).
/// So the effect's deps are the `ref` and what holds the element mounted —
/// the conditions of the branches that control its block, and the `key`s of
/// the element and of the host elements around it, as the component tree
/// reads a component element (`churn::component_tree`). An element a closure
/// or a hook's body builds, or one handed to a component element (its
/// children included), may mount at any render of whoever runs it, and so
/// may one whose mount conditions read more than names: no deps. A literal
/// `ref` is new at every render: no deps, and its body is the effect's, its
/// parameters the node (⊤). Any other `ref` is called by the commit member
/// lowering added (`ir::expr::COMMIT_KEY_PREFIX`), whose body is the effect's.
pub fn extract_ref_commits(cfg: &CFG, hooks: &mut Vec<HookEntry>, next_label: &mut HookLabel) {
    let controls = crate::engine::dominance::controlling_branches(cfg);
    let mut found: Vec<HookEntry> = Vec::new();
    for block in cfg.blocks.values() {
        let held: Option<Vec<Expr>> = controls
            .get(&block.id)
            .into_iter()
            .flatten()
            .map(|b| match cfg.blocks.get(b).map(|b| &b.term) {
                Some(Terminator::Branch { cond, .. }) => mount_fact(cfg, *b, cond),
                _ => None,
            })
            .collect();
        block.for_each_expr(&mut |e| commits_in(e, held.as_deref(), &mut found, next_label));
    }
    for body in hooks.iter().filter_map(HookEntry::body_cfg) {
        body.for_each_expr(&mut |e| commits_in(e, None, &mut found, next_label));
    }
    hooks.extend(found);
}

/// What the branch ending block `branch` on `cond` reads, when it reads only
/// names: the operand a short-circuit temp holds at the branch
/// (`lower_logical`'s `let t = a; if (t) …` reads `a`). `None` otherwise.
fn mount_fact(cfg: &CFG, branch: BlockId, cond: &Expr) -> Option<Expr> {
    let mut fact = cond.peel_ts();
    if let Expr::Var(t) = fact
        && let Some(rhs) = cfg.blocks.get(&branch).and_then(|b| {
            b.stmts.iter().rev().find_map(|s| match s {
                Stmt::Let { var, rhs, .. } | Stmt::Assign { var, rhs, .. } if var == t => Some(rhs),
                _ => None,
            })
        })
    {
        fact = rhs;
    }
    reads_only(fact).then(|| fact.clone())
}

/// `e` reads names and computes on them, and nothing else: no call, no
/// allocation, no function — an expression a deps list may repeat.
fn reads_only(e: &Expr) -> bool {
    match e.peel_ts() {
        Expr::Lit(_)
        | Expr::Var(_)
        | Expr::StateVal(_)
        | Expr::StateSetter(_)
        | Expr::MemoVal(_)
        | Expr::CallbackVal(_) => true,
        Expr::FieldAccess { obj, .. } => reads_only(obj),
        Expr::IndexAccess { arr, idx } => reads_only(arr) && reads_only(idx),
        Expr::BinOp { lhs, rhs, .. } => reads_only(lhs) && reads_only(rhs),
        Expr::UnaryOp { arg, .. } => reads_only(arg),
        _ => false,
    }
}

/// The commit effects of the host elements under `e`, held mounted by `held`
/// (`None`: they may mount at any render) — see [`extract_ref_commits`].
fn commits_in(
    e: &Expr,
    held: Option<&[Expr]>,
    out: &mut Vec<HookEntry>,
    next_label: &mut HookLabel,
) {
    match e {
        Expr::NativeElem {
            props,
            children,
            span,
            prop_spans,
            ..
        } => {
            let fields: &[(String, Expr)] = match props.peel_ts() {
                Expr::ObjectLit { fields, .. } => fields,
                _ => &[],
            };
            // The element's own key, or one a spread brings, holds it and
            // its subtree.
            let held: Option<Vec<Expr>> = held.map(|h| {
                let keys = fields.iter().filter_map(|(k, v)| match k.as_str() {
                    "key" => Some(v.clone()),
                    _ if k.starts_with(crate::ir::expr::SPREAD_KEY_PREFIX) => {
                        Some(Expr::FieldAccess {
                            obj: Box::new(v.clone()),
                            field: "key".to_string(),
                        })
                    }
                    _ => None,
                });
                h.iter().cloned().chain(keys).collect()
            });
            let held = held.filter(|h| h.iter().all(reads_only));
            let at = prop_spans
                .iter()
                .find(|(k, _)| k == "ref")
                .and_then(|(_, s)| *s)
                .or(*span);
            for (k, v) in fields {
                match v.peel_ts() {
                    Expr::FnLit {
                        params, body_cfg, ..
                    } if k == "ref" => {
                        out.push(commit_effect(
                            next_label,
                            bound(params, body_cfg),
                            DepsArg::Absent,
                            at,
                        ));
                    }
                    Expr::FnLit { body_cfg, .. }
                        if k.starts_with(crate::ir::expr::COMMIT_KEY_PREFIX) =>
                    {
                        // The `ref` the member calls (`commit_calls`): the
                        // member it reads first, or the name it calls.
                        let entry = body_cfg.blocks.get(&body_cfg.entry);
                        let callee = match entry.map(|b| (b.stmts.first(), &b.term)) {
                            Some((Some(Stmt::Let { rhs, .. }), _)) => Some(rhs),
                            Some((None, Terminator::Return(Expr::Call { fn_, .. }, _))) => {
                                Some(&**fn_)
                            }
                            _ => None,
                        };
                        let deps = match (&held, callee) {
                            (Some(h), Some(callee)) => {
                                DepsArg::List(crate::ir::hooks::DepsList::exact(
                                    std::iter::once(callee.clone())
                                        .chain(h.iter().cloned())
                                        .collect(),
                                ))
                            }
                            _ => DepsArg::Absent,
                        };
                        out.push(commit_effect(next_label, (**body_cfg).clone(), deps, at));
                    }
                    _ => commits_in(v, None, out, next_label),
                }
            }
            for child in children {
                commits_in(child, held.as_deref(), out, next_label);
            }
        }
        // What a component element receives it mounts when it renders it.
        Expr::CompApp { props, .. } => commits_in(props, None, out, next_label),
        Expr::FnLit { body_cfg, .. } => {
            body_cfg.for_each_expr(&mut |x| commits_in(x, None, out, next_label));
        }
        // The children an element holds in place.
        Expr::ArrayLit { elems, .. } => {
            for x in elems {
                commits_in(x, held, out, next_label);
            }
        }
        Expr::TSAnnotated(x) => commits_in(x, held, out, next_label),
        other => other.for_each_child(&mut |c| commits_in(c, None, out, next_label)),
    }
}

/// A literal `ref`'s body with its parameters bound to the node (⊤).
fn bound(params: &[Var], body_cfg: &CFG) -> CFG {
    let mut cfg = body_cfg.clone();
    if let Some(entry) = cfg.blocks.get_mut(&cfg.entry) {
        let lets = params.iter().map(|p| Stmt::Let {
            var: p.clone(),
            rhs: Expr::SummaryVal(crate::ir::expr::SummaryValue::Top),
            span: None,
        });
        entry.stmts.splice(0..0, lets);
    }
    cfg
}

fn commit_effect(
    next_label: &mut HookLabel,
    body_cfg: CFG,
    deps: DepsArg,
    span: Option<SourceRange>,
) -> HookEntry {
    let label = *next_label;
    *next_label += 1;
    HookEntry::Effect {
        label,
        body_cfg,
        deps,
        span,
        host_ref: true,
    }
}

/// The names [`extract_handlers`] resolves a handler prop through: every
/// `let`/assignment of `cfg` whose right-hand side `pick` takes.
fn bound_handlers<T>(cfg: &CFG, pick: impl Fn(&Expr) -> Option<T>) -> HashMap<&str, T> {
    let mut out = HashMap::new();
    for block in cfg.blocks.values() {
        for stmt in &block.stmts {
            if let Stmt::Let { var, rhs, .. } | Stmt::Assign { var, rhs, .. } = stmt
                && let Some(t) = pick(rhs)
            {
                out.insert(var.as_str(), t);
            }
        }
    }
    out
}

/// The render's names a handler prop written as one is reified through
/// ([`extract_handlers`]): a prop `onClick={h}` with `h` among them, or a
/// literal, is a `Handler` region of its own — a walk of the render does not
/// run it again.
pub(crate) fn handler_names(cfg: &CFG, hooks: &[HookEntry]) -> HashSet<String> {
    let callbacks: HashSet<HookLabel> = hooks
        .iter()
        .filter_map(|h| match h {
            HookEntry::Callback { label, .. } => Some(*label),
            _ => None,
        })
        .collect();
    bound_handlers(cfg, |rhs| match rhs {
        Expr::FnLit { .. } => Some(()),
        Expr::CallbackVal(l) => callbacks.contains(l).then_some(()),
        _ => None,
    })
    .into_keys()
    .map(str::to_string)
    .collect()
}

/// Resolve one event-prop value to a handler body, if analyzable.
fn handler_body(val: &Expr, var_bodies: &HashMap<&str, Handler>) -> Option<Handler> {
    match val {
        Expr::FnLit {
            params, body_cfg, ..
        } => Some((params.clone(), (**body_cfg).clone())),
        Expr::Var(v) => var_bodies.get(v.as_str()).cloned(),
        Expr::TSAnnotated(e) => handler_body(e, var_bodies),
        _ => None,
    }
}

/// A handler's parameters and body.
type Handler = (Vec<Var>, CFG);

fn collect_handlers_in_expr(
    expr: &Expr,
    var_bodies: &HashMap<&str, Handler>,
    found: &mut Vec<HookEntry>,
    next_label: &mut HookLabel,
) {
    match expr {
        Expr::NativeElem {
            props,
            children,
            prop_spans,
            ..
        } => {
            if let Expr::ObjectLit { fields, .. } = props.as_ref() {
                for (name, val) in fields {
                    // Event props: React calls them when the event fires
                    // there. The `ref` runs at commit, an effect of its own
                    // ([`extract_ref_commits`], #412). Other native props are
                    // DOM data, never invoked.
                    if is_native_event_prop(name) {
                        if let Some((params, body_cfg)) = handler_body(val, var_bodies) {
                            let label = *next_label;
                            *next_label += 1;
                            found.push(HookEntry::Handler {
                                label,
                                event: prop_to_event(name),
                                body_cfg,
                                params,
                                span: prop_spans
                                    .iter()
                                    .find(|(k, _)| k == name)
                                    .and_then(|(_, s)| *s),
                                dom_event: is_native_event_prop(name),
                                element: None,
                            });
                        }
                    } else {
                        collect_handlers_in_expr(val, var_bodies, found, next_label);
                    }
                }
            }
            for child in children {
                collect_handlers_in_expr(child, var_bodies, found, next_label);
            }
        }
        // Component props: ANY function-valued prop handed to a component may
        // be invoked by it at arbitrary times — reachability is decided by
        // escape, not by the prop's name (`ref={captureFrame}`, render props,
        // `action={cb}` all fire; the old `onX` filter was a nominal
        // heuristic, TODO.md B). Only FnLits — inline or locally bound —
        // resolve through `handler_body`, so module-level components passed
        // as props (`component={Page}`) never match. Non-function values
        // recurse for nested JSX (incl. `children`). Whether the body is a
        // handler region is the element's resolution's to say, which the
        // engine knows: the entry names the element (#325).
        Expr::CompApp { props, span, .. } => {
            if let Expr::ObjectLit { id, fields } = props.as_ref() {
                for (name, val) in fields {
                    if let Some((params, body_cfg)) = handler_body(val, var_bodies) {
                        let label = *next_label;
                        *next_label += 1;
                        found.push(HookEntry::Handler {
                            label,
                            event: prop_to_event(name),
                            body_cfg,
                            params,
                            // `CompApp` carries no per-prop spans, unlike
                            // `NativeElem`; the element's own position is the
                            // nearest true one, and beats no position at all.
                            span: *span,
                            dom_event: false,
                            element: Some(*id),
                        });
                    } else {
                        collect_handlers_in_expr(val, var_bodies, found, next_label);
                    }
                }
            }
        }
        // Render helpers (`const renderRow = (x) => <Button onClick={...}/>`)
        // run during render: JSX inside any locally-defined closure is
        // reachable, so its handlers must be extracted too.
        Expr::FnLit { body_cfg, .. } => {
            body_cfg
                .for_each_expr(&mut |e| collect_handlers_in_expr(e, var_bodies, found, next_label));
        }
        // Everything else (TSAnnotated, `children` ArrayLits, object props,
        // conditional temps): JSX can ride anywhere — generic descent.
        other => {
            other.for_each_child(&mut |e| {
                collect_handlers_in_expr(e, var_bodies, found, next_label)
            });
        }
    }
}

pub(crate) use crate::ir::expr::{
    invoked_prop, is_event_prop, is_form_action_prop, is_native_event_prop,
};

pub(crate) fn prop_to_event(name: &str) -> String {
    // "onClick" → "click",  "onChange" → "change"
    // Non-`onX` callback props (`ref`, render props) keep their name as-is.
    if is_form_action_prop(name) {
        return "submit".to_string();
    }
    if !is_event_prop(name) {
        return name.to_string();
    }
    let rest = &name[2..];
    let mut s = rest.to_string();
    if let Some(first) = s.get_mut(0..1) {
        first.make_ascii_lowercase();
    }
    s
}

/// Walk `cfg` in block-id order, extract top-level hook calls, and rewrite
/// affected statements in-place. Returns `(hooks, provenance, next_label)`;
/// `provenance` holds one row per extracted hook call (never for handlers).
/// Destructuring is resolved: `__arr_N[0]` → `StateVal(L)`, `__arr_N[1]` → `StateSetter(L)`.
/// A state hook's result kept whole is allocated from `ids`, the file's
/// allocation-site counter ([`Expr::state_pair`]).
pub fn extract_hooks(
    cfg: &mut CFG,
    imports: &ImportCtx<'_>,
    ids: &ExprIds,
) -> (Vec<HookEntry>, Vec<HookProvenance>, HookLabel) {
    let mut ex = Extractor {
        hooks: Vec::new(),
        provenance: Vec::new(),
        label: 0,
        state_temps: HashMap::new(),
        staged: 0,
        imports,
        ids,
    };

    // Collected up front because the loop takes `&mut cfg.blocks` — the ids
    // already come out in order (`CFG::blocks` is a `BTreeMap`).
    let ids: Vec<BlockId> = cfg.blocks.keys().copied().collect();

    for id in ids {
        let block = cfg.blocks.get_mut(&id).unwrap();
        let old = std::mem::take(&mut block.stmts);
        let mut new = BlockOut::default();
        for stmt in old {
            ex.stmt(stmt, &mut new);
        }
        // A hook reached only through `return useThing()` or
        // `if (useThing())` runs too (#4): the terminator's hook calls are
        // staged like a statement's, after the block's statements.
        let block = cfg.blocks.get_mut(&id).unwrap();
        match &mut block.term {
            Terminator::Return(e, span) => {
                let span = *span;
                let staged =
                    ex.stage_hooks(std::mem::replace(e, Expr::Lit(Prim::Unit)), span, &mut new);
                *e = staged;
            }
            Terminator::Branch { cond, span, .. } => {
                let span = *span;
                let staged = ex.stage_hooks(
                    std::mem::replace(cond, Expr::Lit(Prim::Unit)),
                    span,
                    &mut new,
                );
                *cond = staged;
            }
            Terminator::Jump(_) | Terminator::Unreachable => {}
        }
        new.install(cfg, id);
    }

    (ex.hooks, ex.provenance, ex.label)
}

/// What one block's statements become once its hooks are extracted.
///
/// A lazy initializer (`useState(() => …)`) runs during the mount render
/// only, so it cannot sit among the block's statements, which run at every
/// render. Each one cuts the block: the statements before it end in a branch
/// on ⊤ whose taken side runs the initializer, and the rest of the block
/// follows the join — a site that runs on some renders, which is what "the
/// mount render" is to an analysis of every render.
#[derive(Default)]
struct BlockOut {
    stmts: Vec<Stmt>,
    /// The closed segments, each followed by the statement of a lazy
    /// initializer.
    cuts: Vec<(Vec<Stmt>, Stmt)>,
}

impl BlockOut {
    fn push(&mut self, stmt: Stmt) {
        self.stmts.push(stmt);
    }

    /// `stmt` runs at the mount render only, after everything pushed so far.
    fn push_on_mount(&mut self, stmt: Stmt) {
        let before = std::mem::take(&mut self.stmts);
        self.cuts.push((before, stmt));
    }

    /// Write the statements back as block `id`, cut into fresh blocks where
    /// a mount-only statement runs. The block's terminator and its outgoing
    /// edges move to the last segment; its incoming edges stay on `id`.
    fn install(self, cfg: &mut CFG, id: BlockId) {
        use crate::ir::cfg::{Edge, EdgeKind};
        if self.cuts.is_empty() {
            cfg.blocks.get_mut(&id).unwrap().stmts = self.stmts;
            return;
        }
        let mut next: BlockId = cfg.blocks.keys().max().map_or(0, |m| m + 1);
        let term = std::mem::replace(
            &mut cfg.blocks.get_mut(&id).unwrap().term,
            Terminator::Unreachable,
        );
        let outgoing: Vec<usize> = (0..cfg.edges.len())
            .filter(|&i| cfg.edges[i].from == id)
            .collect();
        let mut cur = id;
        for (stmts, on_mount) in self.cuts {
            let (then_, join) = (next, next + 1);
            next += 2;
            let block = cfg.blocks.get_mut(&cur).unwrap();
            block.stmts = stmts;
            block.term = Terminator::Branch {
                cond: Expr::SummaryVal(crate::ir::expr::SummaryValue::Top),
                then_,
                else_: join,
                span: None,
                chain_link: false,
            };
            cfg.blocks.insert(
                then_,
                BasicBlock {
                    id: then_,
                    stmts: vec![on_mount],
                    term: Terminator::Jump(join),
                },
            );
            cfg.blocks.insert(
                join,
                BasicBlock {
                    id: join,
                    stmts: vec![],
                    term: Terminator::Unreachable,
                },
            );
            for (from, to, kind) in [
                (cur, then_, EdgeKind::IfTrue),
                (cur, join, EdgeKind::IfFalse),
                (then_, join, EdgeKind::Unconditional),
            ] {
                cfg.edges.push(Edge { from, to, kind });
            }
            cur = join;
        }
        let last = cfg.blocks.get_mut(&cur).unwrap();
        last.stmts = self.stmts;
        last.term = term;
        for i in outgoing {
            cfg.edges[i].from = cur;
        }
    }
}

/// The state of one body's hook extraction.
struct Extractor<'i, 'a> {
    hooks: Vec<HookEntry>,
    provenance: Vec<HookProvenance>,
    label: HookLabel,
    /// Array-destructuring temps (e.g. "__arr_42") → hook label, for
    /// useState/useReducer.
    state_temps: HashMap<String, HookLabel>,
    /// Hook arguments staged so far, for fresh temp names.
    staged: usize,
    imports: &'i ImportCtx<'a>,
    /// The file's allocation-site counter, for the pairs state hooks return.
    ids: &'i ExprIds,
}

impl Extractor<'_, '_> {
    fn stmt(&mut self, stmt: Stmt, out: &mut BlockOut) {
        match stmt {
            Stmt::Let {
                var,
                rhs,
                span: stmt_span,
            } => match try_consume_hook_call(rhs, self.imports) {
                Ok((call, args, site)) => {
                    let (lbl, entry) = self.hook_call(&call, args, site, stmt_span, out);
                    let is_state_like = call.is_react
                        && matches!(call.origin_name.as_str(), "useState" | "useReducer");
                    let is_arr_temp = var.starts_with("__arr_");
                    // Array-destructured useState/useReducer binds nothing: the
                    // temp's index reads are rewritten by `rewrite_expr`.
                    let marker = (!(is_state_like && is_arr_temp))
                        .then(|| hook_result_expr(&call, lbl, entry.as_ref(), self.ids));
                    if let Some(entry) = entry {
                        self.hooks.push(entry);
                    }

                    // Record the binding variable on Custom hooks (their import
                    // source and resolved file come from the classification).
                    if let Some(HookEntry::Custom { binding, .. }) = self.hooks.last_mut() {
                        // `__arr_N` / `__obj_N` is a lowering temp, never a source name.
                        if !crate::ir::splice::is_destructuring_temp(&var) {
                            *binding = Some(var.clone());
                        }
                    }

                    match marker {
                        Some(rhs) => out.push(Stmt::Let {
                            var,
                            rhs,
                            span: stmt_span,
                        }),
                        None => {
                            self.state_temps.insert(var, lbl);
                        }
                    }
                }
                Err(rhs) => {
                    let rhs = self.stage_hooks(rhs, stmt_span, out);
                    out.push(Stmt::Let {
                        var,
                        rhs: rewrite_expr(rhs, &self.state_temps),
                        span: stmt_span,
                    });
                }
            },
            Stmt::ExprStmt(expr, stmt_span) => match try_consume_hook_call(expr, self.imports) {
                Ok((call, args, site)) => {
                    let (lbl, entry) = self.hook_call(&call, args, site, stmt_span, out);
                    let marker = marker_val(entry.as_ref());
                    if let Some(entry) = entry {
                        self.hooks.push(entry);
                    }
                    // Void hooks (useEffect, bare custom calls): leave a marker so
                    // the call-site block stays recoverable from the CFG.
                    out.push(Stmt::ExprStmt(Expr::HookMarker(lbl, marker), stmt_span));
                }
                // The iteration of a `useState` pair, React's array, runs
                // nothing of the program, and its temp is no longer bound.
                Err(Expr::UnaryOp {
                    op: UnaryOp::Iterate,
                    arg,
                }) if matches!(&*arg, Expr::Var(v) if self.state_temps.contains_key(v)) => {}
                Err(expr) => {
                    let expr = self.stage_hooks(expr, stmt_span, out);
                    out.push(Stmt::ExprStmt(
                        rewrite_expr(expr, &self.state_temps),
                        stmt_span,
                    ));
                }
            },
            Stmt::Assign { var, rhs, span } => {
                let rhs = self.stage_hooks(rhs, span, out);
                out.push(Stmt::Assign {
                    var,
                    rhs: rewrite_expr(rhs, &self.state_temps),
                    span,
                });
            }
            Stmt::MemberWrite {
                id,
                obj,
                key,
                rhs,
                span,
            } => {
                let obj = self.stage_hooks(obj, span, out);
                let key = match key {
                    MemberKey::Field(f) => MemberKey::Field(f),
                    MemberKey::Index(idx) => MemberKey::Index(self.stage_hooks(idx, span, out)),
                };
                let rhs = self.stage_hooks(rhs, span, out);
                out.push(Stmt::MemberWrite {
                    id,
                    obj: rewrite_expr(obj, &self.state_temps),
                    key: match key {
                        MemberKey::Field(f) => MemberKey::Field(f),
                        MemberKey::Index(idx) => {
                            MemberKey::Index(rewrite_expr(idx, &self.state_temps))
                        }
                    },
                    rhs: rewrite_expr(rhs, &self.state_temps),
                    span,
                });
            }
        }
    }

    /// Bind every hook call inside `expr` to a temp of its own, extracted by a
    /// statement right before the one `expr` belongs to, and return `expr`
    /// reading the temps (#233). A hook nested in an expression — `[v,
    /// useCallback(…)]`, `f(useMemo(…))`, `x = c && useX()`'s arm — or
    /// written in a terminator (`return useThing()`, `if (useThing())`, #4)
    /// runs at that render like any other, and only a statement that is the
    /// hook call is one the extractor takes: left nested, it was a call of
    /// an unknown function, its hook missing from every rule. Calls are
    /// staged in evaluation order; the statement's other operands run after
    /// them, the reordering hook arguments already take (#193) — a hook call
    /// has no effect a sibling operand of the same statement can observe. A
    /// function literal is not entered: its hooks run when it is called.
    fn stage_hooks(&mut self, expr: Expr, span: Option<SourceRange>, out: &mut BlockOut) -> Expr {
        let is_hook_call = |e: &Expr| match e {
            Expr::Call { fn_, .. } => self.imports.classify_callee(fn_).is_some(),
            Expr::TSAnnotated(inner) => matches!(&**inner,
                Expr::Call { fn_, .. } if self.imports.classify_callee(fn_).is_some()),
            _ => false,
        };
        if is_hook_call(&expr) {
            let var = format!("__hook_{}", self.staged);
            self.staged += 1;
            self.stmt(
                Stmt::Let {
                    var: var.clone(),
                    rhs: expr,
                    span,
                },
                out,
            );
            return Expr::Var(var);
        }
        let mut expr = expr;
        expr.for_each_child_mut(&mut |child| {
            let taken = std::mem::replace(child, Expr::Lit(Prim::Unit));
            *child = self.stage_hooks(taken, span, out);
        });
        expr
    }

    /// Label one hook call and build its entry, once its arguments are
    /// staged in the render body.
    /// The hook call at `site`: its label and entry.
    fn hook_call(
        &mut self,
        call: &ResolvedHookCall,
        args: Vec<Expr>,
        site: ExprId,
        span: Option<SourceRange>,
        out: &mut BlockOut,
    ) -> (HookLabel, Option<HookEntry>) {
        let staged = self.stage_args(call, &args, site, span, out);
        let lbl = self.label;
        self.label += 1;
        self.provenance.push(call.provenance(lbl, span));
        let positional = Expr::positional_args(&args).len() == args.len();
        let mut entry = if call.is_react && call.origin_name == "useImperativeHandle" && positional
        {
            Some(self.imperative_handle(lbl, args, span, site))
        } else {
            make_hook_entry(call, lbl, args, span, site)
        };
        if let Some(HookEntry::Custom { args, .. }) = &mut entry {
            *args = staged;
        }
        (lbl, entry)
    }

    /// `useImperativeHandle(ref, create, deps)` is a layout effect
    /// (mountImperativeHandle, react-dom-client 19.3.1 l.9111) whose deps are
    /// `deps` and `ref`.
    fn imperative_handle(
        &self,
        label: HookLabel,
        args: Vec<Expr>,
        span: Option<SourceRange>,
        create_site: ExprId,
    ) -> HookEntry {
        let mut args = args.into_iter();
        let target = args.next().unwrap_or(Expr::Lit(Prim::Unit));
        let create = args.next().unwrap_or(Expr::Lit(Prim::Unit));
        let deps = match args.next() {
            None => DepsArg::Absent,
            Some(Expr::ArrayLit {
                id,
                mut elems,
                arity,
                spread_at,
            }) => {
                elems.push(target.clone());
                let arity = match arity {
                    Arity::Exact(n) => Arity::Exact(n + 1),
                    Arity::AtLeast(n) => Arity::AtLeast(n + 1),
                };
                DepsArg::from_expr(Expr::ArrayLit {
                    id,
                    elems,
                    arity,
                    spread_at,
                })
            }
            Some(other) => DepsArg::from_expr(other),
        };
        HookEntry::Effect {
            label,
            body_cfg: self.imperative_handle_effect(target, create, span, create_site),
            deps,
            span,
            host_ref: false,
        }
    }

    /// React's `imperativeHandleEffect` (react-dom-client 19.3.1 l.9089): a
    /// `ref` function is called with `create()`, and its cleanup calls what it
    /// returned, or calls it with `null`; a `ref` object holds `create()` in
    /// its `current` until the cleanup; given no `ref`, nothing runs. The
    /// write of `current` is in a function of React's: it is no mutation the
    /// component makes of its props.
    fn imperative_handle_effect(
        &self,
        target: Expr,
        create: Expr,
        span: Option<SourceRange>,
        create_site: ExprId,
    ) -> CFG {
        let call = |id, fn_: Expr, args| Expr::Call {
            id,
            fn_: Box::new(fn_),
            args,
        };
        let is_function = |e: &Expr| Expr::BinOp {
            op: BinOp::Eq,
            lhs: Box::new(Expr::UnaryOp {
                op: UnaryOp::TypeOf,
                arg: Box::new(e.clone()),
            }),
            rhs: Box::new(Expr::Lit(Prim::String("function".into()))),
        };
        let cleanup = |body_cfg| Expr::FnLit {
            id: self.ids.next(),
            params: vec![],
            body_cfg: std::sync::Arc::new(body_cfg),
        };
        let bind = |var: &str, rhs| Stmt::Let {
            var: var.to_string(),
            rhs,
            span,
        };
        let set_current = Expr::FnLit {
            id: self.ids.next(),
            params: vec!["__ref".to_string(), "__value".to_string()],
            body_cfg: std::sync::Arc::new(blocks_cfg(vec![(
                vec![Stmt::MemberWrite {
                    id: self.ids.next_call(),
                    obj: Expr::Var("__ref".to_string()),
                    key: MemberKey::Field("current".into()),
                    rhs: Expr::Var("__value".to_string()),
                    span,
                }],
                Terminator::Return(Expr::Lit(Prim::Unit), None),
            )])),
        };
        let sets_current = |value| {
            let setter = Expr::Var("__set_current".to_string());
            let args = vec![target.clone(), value];
            Stmt::ExprStmt(call(self.ids.next_call(), setter, args), span)
        };
        let nothing = || Terminator::Return(Expr::Lit(Prim::Unit), None);
        let handle = Expr::Var("__handle".to_string());
        let ref_cleanup = Expr::Var("__ref_cleanup".to_string());
        let given = Expr::BinOp {
            op: BinOp::LooseNeq,
            lhs: Box::new(target.clone()),
            rhs: Box::new(Expr::Lit(Prim::Null)),
        };
        let detach = call(
            self.ids.next_call(),
            target.clone(),
            vec![Expr::Lit(Prim::Null)],
        );
        let undo_call = blocks_cfg(vec![
            (vec![], branch(is_function(&ref_cleanup), 1, 2)),
            (
                vec![],
                Terminator::Return(call(self.ids.next_call(), ref_cleanup, vec![]), None),
            ),
            (vec![], Terminator::Return(detach, None)),
        ]);
        let undo_write = blocks_cfg(vec![(vec![sets_current(Expr::Lit(Prim::Null))], nothing())]);
        blocks_cfg(vec![
            (vec![], branch(given, 1, 4)),
            (
                vec![bind("__handle", call(create_site, create, vec![]))],
                branch(is_function(&target), 2, 3),
            ),
            (
                vec![bind(
                    "__ref_cleanup",
                    call(self.ids.next_call(), target.clone(), vec![handle.clone()]),
                )],
                Terminator::Return(cleanup(undo_call), None),
            ),
            (
                vec![bind("__set_current", set_current), sets_current(handle)],
                Terminator::Return(cleanup(undo_write), None),
            ),
            (vec![], nothing()),
        ])
    }

    /// Evaluate a hook call's arguments where React does: in the render body,
    /// before the hook, at every render (#193).
    ///
    /// The entry takes the arguments out of the render CFG, so a call written
    /// in one — `useState(setA(1))`, `useMemo(f, [setA(1)])`,
    /// `useThing(load())` — was a call no render pass ran: no write in the
    /// render phase, a `verified setter-in-render`. An argument that runs a
    /// call (outside a function literal, which only creates a closure) is now
    /// bound to a temp by a render statement ahead of the hook's marker, so
    /// the interpreter, the writer relation and every render-body rule see it
    /// run. Returns what stands for each argument's value there: the temp, or
    /// the argument itself when evaluating it runs nothing.
    ///
    /// A custom hook receives the values — its body is spliced with its
    /// parameters bound to its arguments — so its entry takes them and the
    /// call runs once. A modeled React hook's entry keeps the expressions,
    /// which its readers take syntactically (`lazy-init`, the deps rules) and
    /// the engine evaluates without effects.
    ///
    /// A lazy initializer — a function handed to `useState`, or `useReducer`'s
    /// third argument — runs during the mount render only, which
    /// [`BlockOut::push_on_mount`] models, as a call at the hook's `site`.
    fn stage_args(
        &mut self,
        call: &ResolvedHookCall,
        args: &[Expr],
        site: ExprId,
        span: Option<SourceRange>,
        out: &mut BlockOut,
    ) -> Vec<Expr> {
        let mut values: Vec<Expr> = Vec::with_capacity(args.len());
        for arg in args {
            if !runs_a_call(arg) {
                values.push(arg.clone());
                continue;
            }
            // A spread's operand is what runs; the argument stays a spread.
            let (operand, spread) = match arg {
                Expr::Spread(inner) => (&**inner, true),
                other => (other, false),
            };
            let var = format!("__hookarg_{}", self.staged);
            self.staged += 1;
            self.stmt(
                Stmt::Let {
                    var: var.clone(),
                    rhs: operand.clone(),
                    span,
                },
                out,
            );
            values.push(match spread {
                true => Expr::Spread(Box::new(Expr::Var(var))),
                false => Expr::Var(var),
            });
        }
        if let Some(lazy) = lazy_initializer(call, args) {
            let fn_ = values[lazy.callee].clone();
            let args = lazy.args.iter().map(|&i| values[i].clone()).collect();
            out.push_on_mount(Stmt::ExprStmt(
                Expr::Call {
                    id: site,
                    fn_: Box::new(fn_),
                    args,
                },
                span,
            ));
        }
        values
    }
}

/// The call React makes at mount to a hook's lazy initializer: argument
/// `callee`, applied to arguments `args` (positions in the hook call).
struct LazyInit {
    callee: usize,
    args: Vec<usize>,
}

/// `useState(init)` calls `init()` at mount when it is a function;
/// `useReducer(r, arg, init)` calls `init(arg)`. Fail-closed: anything that
/// may evaluate to a function is called.
fn lazy_initializer(call: &ResolvedHookCall, args: &[Expr]) -> Option<LazyInit> {
    if !call.is_react {
        return None;
    }
    let (callee, applied) = match call.origin_name.as_str() {
        "useState" => (0, vec![]),
        "useReducer" if args.len() > 2 => (2, vec![1]),
        _ => return None,
    };
    let may_be_function = !matches!(
        args.get(callee).map(Expr::peel_ts),
        None | Some(
            Expr::Lit(_)
                | Expr::ObjectLit { .. }
                | Expr::ArrayLit { .. }
                | Expr::BinOp { .. }
                | Expr::UnaryOp { .. }
                | Expr::NativeElem { .. }
                | Expr::CompApp { .. }
                | Expr::New { .. }
        )
    );
    may_be_function.then_some(LazyInit {
        callee,
        args: applied,
    })
}

/// Does evaluating `e` run a call? Not inside a function literal: evaluating
/// one creates a closure and runs nothing.
fn runs_a_call(e: &Expr) -> bool {
    if matches!(e, Expr::Call { .. } | Expr::New { .. }) {
        return true;
    }
    let mut found = false;
    e.for_each_child(&mut |c| found = found || runs_a_call(c));
    found
}

// ── Hook call detection ───────────────────────────────────────────────────────

/// Identity of one hook call, resolved through the file's imports
/// (ADR-023 step 1). What `make_hook_entry` and the provenance row consume.
#[derive(Debug, Clone)]
pub struct ResolvedHookCall {
    /// Name the origin defines the hook under — the *imported* name for an
    /// aliased import (`useMemo` for `import { useMemo as useM }`), never
    /// the local alias.
    pub origin_name: String,
    /// `true` iff the call is React's own hook (modeled semantics apply).
    pub is_react: bool,
    /// Raw import specifier, retained even when it also resolved to a file
    /// (a self-aliased package keeps its `SummaryRegistry` scope).
    pub specifier: Option<String>,
    /// File the definition resolved to; the current file for a local decl.
    pub resolved_file: Option<PathBuf>,
    /// What code the call may run besides what the import settles.
    pub callee: HookCallee,
}

impl ResolvedHookCall {
    fn provenance(&self, label: HookLabel, span: Option<SourceRange>) -> HookProvenance {
        HookProvenance {
            label,
            origin_hook: self.origin_name.clone(),
            react: self.is_react,
            specifier: self.specifier.clone(),
            file: self.resolved_file.clone(),
            inlined: false,
            internal: false,
            span,
        }
    }

    /// `import_source` as `HookEntry::Custom` defines it: an npm package
    /// specifier. A relative specifier is a file, not a package.
    fn import_source(&self) -> Option<String> {
        self.specifier.clone().filter(|s| !s.starts_with('.'))
    }
}

/// Returns `Ok((call, args))` if `expr` is a hook call; else `Err(expr)`.
/// A `TSAnnotated` wrapper (`useState<T>(..)`) is looked through — the product
/// value domain (ADR-015) no longer needs the generic-argument type hint.
fn try_consume_hook_call(
    expr: Expr,
    imports: &ImportCtx<'_>,
) -> Result<(ResolvedHookCall, Vec<Expr>, ExprId), Expr> {
    match expr {
        Expr::TSAnnotated(inner) => {
            if let Expr::Call { id, fn_, args } = *inner {
                match imports.classify_call(id, &fn_) {
                    Some(call) => Ok((call, args, id)),
                    None => Err(Expr::TSAnnotated(Box::new(Expr::Call { id, fn_, args }))),
                }
            } else {
                Err(Expr::TSAnnotated(inner))
            }
        }
        Expr::Call { id, fn_, args } => match imports.classify_call(id, &fn_) {
            Some(call) => Ok((call, args, id)),
            None => Err(Expr::Call { id, fn_, args }),
        },
        other => Err(other),
    }
}

/// Import context deciding a hook call's identity by provenance
/// (ADR-023 step 1). Fail-closed: an imported binding classifies only from
/// what its import declaration proves ([`HookOrigin`]); name-shape guessing
/// survives solely for unimported bare names (test sources, globals).
pub struct ImportCtx<'a> {
    /// Hook-relevant imported bindings → proven origin.
    pub origins: &'a HashMap<String, HookOrigin>,
    /// Local names bound to the `react` module itself
    /// (`import React from "react"`, `import * as R from "react"`).
    pub react_ns: &'a HashSet<String>,
    /// `use*` functions defined in this file (JS scoping: a local
    /// definition shadows any same-named import or global).
    pub local_hooks: &'a HashSet<String>,
    /// Import bindings a member hook call's receiver is read through
    /// (#434): a namespace of a program file, any binding of a package.
    pub receivers: &'a HashMap<String, ReceiverOrigin>,
    /// File being lowered — provenance of locally-defined hooks, so the
    /// `(file, name)` registry lookup stays precise. `None` for hand-built IR.
    pub current_file: Option<&'a Path>,
    /// Names a body binds to what an argument names, ahead of every other
    /// reading (#342): the parameters of a function whose returned closure is
    /// a hook, bound to the module call's arguments. `Some`: the argument is
    /// that hook. `None`: the argument is a value that is no hook.
    pub bound: &'a HashMap<String, Option<ResolvedHookCall>>,
    /// The member calls whose receiver a scope binds where the call is
    /// written (the JSX scope scan, #451), as lowering finds them. `None`
    /// for a body lowered without the file's scopes.
    pub scoped: Option<&'a std::cell::RefCell<HashSet<ExprId>>>,
}

impl ImportCtx<'static> {
    /// Context with no import information: every `use*` call classifies as
    /// React's. For tests and IR built without a source program.
    pub fn empty() -> Self {
        use std::sync::LazyLock;
        static ORIGINS: LazyLock<HashMap<String, HookOrigin>> = LazyLock::new(HashMap::new);
        static NAMES: LazyLock<HashSet<String>> = LazyLock::new(HashSet::new);
        ImportCtx {
            origins: &ORIGINS,
            react_ns: &NAMES,
            local_hooks: &NAMES,
            receivers: Self::no_receivers(),
            current_file: None,
            bound: Self::unbound(),
            scoped: None,
        }
    }

    /// No import binding a receiver is read through.
    pub fn no_receivers() -> &'static HashMap<String, ReceiverOrigin> {
        use std::sync::LazyLock;
        static RECEIVERS: LazyLock<HashMap<String, ReceiverOrigin>> = LazyLock::new(HashMap::new);
        &RECEIVERS
    }

    /// No name bound by an argument: [`ImportCtx::bound`] of every body but
    /// a hook value's.
    pub fn unbound() -> &'static HashMap<String, Option<ResolvedHookCall>> {
        use std::sync::LazyLock;
        static BOUND: LazyLock<HashMap<String, Option<ResolvedHookCall>>> =
            LazyLock::new(HashMap::new);
        &BOUND
    }
}

impl ImportCtx<'_> {
    /// The React hook `name` is, by the hook's own name: what a hook alias's
    /// arms must be ([`super::hook_detector::HookAlias`]).
    pub(crate) fn react_hook(&self, name: &str) -> Option<String> {
        self.classify_callee(&Expr::Var(name.to_string()))
            .filter(|c| c.is_react)
            .map(|c| c.origin_name)
    }

    /// What the receiver of a member hook call is read through (#434): a
    /// namespace import of a program file read directly, or a package
    /// import at the root of any member chain.
    fn receiver(&self, obj: &Expr) -> Option<&ReceiverOrigin> {
        match obj.peel_ts() {
            Expr::Var(r) => self.receivers.get(r),
            Expr::FieldAccess { obj, .. } => self
                .receiver(obj)
                .filter(|o| matches!(o, ReceiverOrigin::Package { .. })),
            _ => None,
        }
    }

    /// Resolve a callee to a hook identity, or `None` for a plain call.
    ///
    /// - bare `name(...)`: a local `use*` definition shadows everything
    ///   (JS scoping); then the [`HookOrigin`] map decides by provenance —
    ///   including a non-`use` alias of a hook import and an aliased React
    ///   hook; an unimported hook-shaped name stays React's by convention
    ///   (test sources, globals).
    /// - `ns.useX(...)`: React's iff `ns` is bound to the `react` module or
    ///   is the conventional unimported global `React`; else the receiver's
    ///   import decides ([`Self::receiver`]): a namespace of a program file
    ///   is that file's export, a package's binding that package's hook.
    ///   Any other receiver settles nothing: the program hook of the
    ///   member's name, or code the analysis does not see (#451).
    pub(crate) fn classify_callee(&self, fn_: &Expr) -> Option<ResolvedHookCall> {
        self.classify(fn_, false)
    }

    /// [`Self::classify_callee`] for the call `id`, whose receiver is no
    /// import where a scope binds it at the call (#451).
    fn classify_call(&self, id: ExprId, fn_: &Expr) -> Option<ResolvedHookCall> {
        let scoped = self.scoped.is_some_and(|s| s.borrow().contains(&id));
        self.classify(fn_, scoped)
    }

    fn classify(&self, fn_: &Expr, scoped: bool) -> Option<ResolvedHookCall> {
        match fn_ {
            Expr::Var(name) => {
                if let Some(bound) = self.bound.get(name) {
                    return bound.clone();
                }
                if self.local_hooks.contains(name) {
                    return Some(ResolvedHookCall {
                        origin_name: name.clone(),
                        is_react: false,
                        specifier: None,
                        resolved_file: self.current_file.map(Path::to_path_buf),
                        callee: HookCallee::Named,
                    });
                }
                if let Some(origin) = self.origins.get(name) {
                    return Some(match origin {
                        HookOrigin::React { imported } => ResolvedHookCall {
                            origin_name: imported.clone(),
                            is_react: true,
                            specifier: Some("react".to_string()),
                            resolved_file: None,
                            callee: HookCallee::Named,
                        },
                        HookOrigin::File {
                            file,
                            specifier,
                            imported,
                            default,
                        } => ResolvedHookCall {
                            origin_name: imported.clone(),
                            is_react: false,
                            specifier: Some(specifier.clone()),
                            resolved_file: Some(file.clone()),
                            callee: match default {
                                true => HookCallee::Default,
                                false => HookCallee::Named,
                            },
                        },
                        HookOrigin::Package {
                            specifier,
                            imported,
                        } => ResolvedHookCall {
                            origin_name: imported.clone(),
                            is_react: false,
                            specifier: Some(specifier.clone()),
                            resolved_file: None,
                            callee: HookCallee::Named,
                        },
                    });
                }
                // Unimported bare name: hook-shaped is presumed React's.
                // (Shared predicate `super::is_hook_name` — the looser
                // `starts_with("use")` misclassified `userId()` as a hook.)
                super::is_hook_name(name).then(|| ResolvedHookCall {
                    origin_name: name.clone(),
                    is_react: true,
                    specifier: None,
                    resolved_file: None,
                    callee: HookCallee::Named,
                })
            }
            // React.useState / R.useMemo / store.useThing.
            Expr::FieldAccess { obj, field } if super::is_hook_name(field) => {
                let is_react = match obj.as_ref() {
                    Expr::Var(ns) => self.react_ns.contains(ns) || ns == "React",
                    _ => false,
                };
                let receiver = (!scoped).then(|| self.receiver(obj)).flatten();
                let (specifier, resolved_file, callee) = match receiver {
                    _ if is_react => (None, None, HookCallee::Named),
                    Some(ReceiverOrigin::Namespace { file, specifier }) => (
                        Some(specifier.clone()),
                        Some(file.clone()),
                        HookCallee::Named,
                    ),
                    Some(ReceiverOrigin::Package { specifier }) => {
                        (Some(specifier.clone()), None, HookCallee::Named)
                    }
                    None => (None, None, HookCallee::Either),
                };
                Some(ResolvedHookCall {
                    origin_name: field.clone(),
                    is_react,
                    specifier,
                    resolved_file,
                    callee,
                })
            }
            _ => None,
        }
    }
}

// ── HookEntry construction ────────────────────────────────────────────────────

/// React's effect hooks: the IR lowers each to the same `HookEntry::Effect`.
const EFFECT_HOOKS: &[&str] = &["useEffect", "useLayoutEffect", "useInsertionEffect"];

/// `name` is one of React's effect hooks.
pub(crate) fn is_effect_hook(name: &str) -> bool {
    EFFECT_HOOKS.contains(&name)
}

/// The entry React's hook `name` called with `args` lowers to — what a call
/// through an alias of it is ([`crate::ir::HookIR::alias_of`]).
pub fn react_hook_entry(
    name: &str,
    label: HookLabel,
    args: Vec<Expr>,
    span: Option<SourceRange>,
    site: ExprId,
) -> Option<HookEntry> {
    let call = ResolvedHookCall {
        origin_name: name.to_string(),
        is_react: true,
        specifier: Some("react".to_string()),
        resolved_file: None,
        callee: HookCallee::Named,
    };
    make_hook_entry(&call, label, args, span, site)
}

/// The entry of a hook call; `site` is the call's own site, where React's
/// call of a callback argument the entry keeps as a body takes place.
fn make_hook_entry(
    call: &ResolvedHookCall,
    label: HookLabel,
    args: Vec<Expr>,
    span: Option<SourceRange>,
    site: ExprId,
) -> Option<HookEntry> {
    let name = call.origin_name.as_str();
    // A React hook reads its arguments by position, which a spread hides
    // (`useEffect(...args)`): the call is a hook the analysis does not model,
    // whose arguments its marker hands out (#254).
    let spread = Expr::positional_args(&args).len() < args.len();
    let mut it = args.into_iter();
    if !call.is_react || spread {
        // A hook, but not React's (defined locally, or imported from a
        // package or a local file): a Custom hook like any other, resolved
        // through the HookRegistry / SummaryRegistry. `name` is the origin's
        // own name, so the `(file, name)` registry lookup matches even when
        // the call site binds it under an alias.
        return Some(HookEntry::Custom {
            label,
            name: name.to_string(),
            args: it.collect(),
            deps: DepsArg::Absent,
            binding: None,
            import_source: call.import_source(),
            resolved_file: call.resolved_file.clone(),
            callee: call.callee,
            span,
        });
    }
    match name {
        "useState" => {
            let init = it.next().unwrap_or(Expr::Lit(Prim::Unit));
            Some(HookEntry::State {
                label,
                init,
                reducer: None,
                span,
            })
        }
        _ if EFFECT_HOOKS.contains(&name) => {
            let body_cfg = hook_body_cfg(it.next(), site);
            let deps = it.next().map_or(DepsArg::Absent, DepsArg::from_expr);
            Some(HookEntry::Effect {
                label,
                body_cfg,
                deps,
                span,
                host_ref: false,
            })
        }
        "useMemo" => {
            let body_cfg = hook_body_cfg(it.next(), site);
            let deps = it.next().map_or(DepsArg::Absent, DepsArg::from_expr);
            Some(HookEntry::Memo {
                label,
                body_cfg,
                deps,
                span,
            })
        }
        "useCallback" => {
            // No `FnLit` means no parameter list either: an empty one
            // subtracts nothing from the body's free variables, so captures are
            // over-approximated rather than missed.
            let (params, body_cfg, literal) = match it.next() {
                Some(Expr::FnLit {
                    params, body_cfg, ..
                }) => (params, unwrap_body(body_cfg), true),
                other => (vec![], hook_body_cfg(other, site), false),
            };
            let deps = it.next().map_or(DepsArg::Absent, DepsArg::from_expr);
            Some(HookEntry::Callback {
                label,
                body_cfg,
                params,
                literal,
                deps,
                span,
            })
        }
        "useRef" => {
            let init = it.next().unwrap_or(Expr::Lit(Prim::Null));
            Some(HookEntry::Ref { label, init, span })
        }
        "useReducer" => {
            // A state slot whose writes go through the reducer: `dispatch(a)`
            // stores `reducer(state, a)`. A missing reducer is still one —
            // the next state is then unknown, never the action.
            let reducer = Some(it.next().unwrap_or(Expr::Lit(Prim::Unit)));
            let init = it.next().unwrap_or(Expr::Lit(Prim::Unit));
            Some(HookEntry::State {
                label,
                init,
                reducer,
                span,
            })
        }
        _ if name.starts_with("use") => {
            // React's own but unmodeled (useContext, useId, useTransition…):
            // a Custom row whose provenance keeps the `react` specifier.
            let args: Vec<Expr> = it.collect();
            Some(HookEntry::Custom {
                label,
                name: name.to_string(),
                args,
                deps: DepsArg::Absent,
                binding: None,
                import_source: call.import_source(),
                resolved_file: None,
                callee: HookCallee::Named,
                span,
            })
        }
        _ => None,
    }
}

/// What a hook-call marker reads as, decided by the entry the engine actually
/// built rather than by "is the name React's".
///
/// Being React's own hook is not the question — `useContext`, `useId`,
/// `useOptimistic` and friends are React's and the engine has no model for any
/// of them, so `make_hook_entry` files them as `Custom` like any other unknown
/// hook. Answering `Undefined` for those made their return *provably stable*
/// (`to_stability` joins `Stable` for `undef`) and silenced every
/// stability-gated rule on a context value — the same false negative the
/// `Undefined`/`Unknown` split was introduced to close, left open on React's
/// side of it.
///
/// `Undefined` is therefore reserved for the one hook the engine models as
/// genuinely value-less: an effect returns nothing. A ref is *not* value-less —
/// it is a container with a constant identity, which is `StableRef`. Reading it
/// as `undefined` was stable enough for the deps rules and blind everywhere
/// identity is what matters.
fn marker_val(entry: Option<&HookEntry>) -> MarkerVal {
    match entry {
        Some(HookEntry::Effect { .. }) => MarkerVal::Undefined,
        Some(HookEntry::Ref { .. }) => MarkerVal::StableRef,
        _ => MarkerVal::Unknown,
    }
}

/// IR expression that replaces a hook call at its binding site.
fn hook_result_expr(
    call: &ResolvedHookCall,
    label: HookLabel,
    entry: Option<&HookEntry>,
    ids: &ExprIds,
) -> Expr {
    if !call.is_react {
        // Custom hooks bind an opaque marker; the engine resolves the real
        // value via HookRegistry inlining or a summary. The marker keeps the
        // call-site block recoverable (`collect_hook_calls`).
        return Expr::HookMarker(label, MarkerVal::Unknown);
    }
    match call.origin_name.as_str() {
        // Kept whole, a state hook's result is the pair React returns
        // (#283): `t[1]` is the setter, and `t` a new array at every render.
        "useState" | "useReducer" => Expr::state_pair(ids.next(), label),
        "useMemo" => Expr::MemoVal(label),
        "useCallback" => Expr::CallbackVal(label),
        _ => Expr::HookMarker(label, marker_val(entry)),
    }
}

// ── Argument extraction ───────────────────────────────────────────────────────

/// Arc::try_unwrap succeeds if this is the sole owner (always true since the
/// Expr was just produced by lowering). Fall back to clone for safety.
fn unwrap_body(body_cfg: std::sync::Arc<CFG>) -> CFG {
    std::sync::Arc::try_unwrap(body_cfg).unwrap_or_else(|arc| (*arc).clone())
}

/// The body a hook's callback argument runs.
///
/// A literal `() => {…}` contributes its own CFG. Anything else — a variable, a
/// member access, a call returning a function — is *not* unanalysable: the hook
/// invokes it, so the body is exactly that invocation, returning what it
/// returns (a memo's value, an effect's cleanup), and the engine resolves the
/// callee from the env like any other call.
///
/// The previous fallback handed back an `Unreachable` CFG, which claimed the
/// callback did nothing at all: ⊥ where ⊤ was required. `useEffect(handler)`
/// came out clean *and certified* `verified infinite-loop`, while the same body
/// written inline was reported.
///
/// That invocation takes place at the hook call, `site`.
fn hook_body_cfg(arg: Option<Expr>, site: ExprId) -> CFG {
    let ret = match arg {
        Some(Expr::FnLit { body_cfg, .. }) => return unwrap_body(body_cfg),
        Some(callee) => Expr::Call {
            id: site,
            fn_: Box::new(callee),
            args: vec![],
        },
        // No callback argument at all — not valid React; nothing runs.
        None => Expr::Lit(Prim::Unit),
    };
    blocks_cfg(vec![(vec![], Terminator::Return(ret, None))])
}

fn branch(cond: Expr, then_: BlockId, else_: BlockId) -> Terminator {
    Terminator::Branch {
        cond,
        then_,
        else_,
        span: None,
        chain_link: false,
    }
}

/// The body made of `blocks`, each named by its position, entered at the
/// first.
fn blocks_cfg(blocks: Vec<(Vec<Stmt>, Terminator)>) -> CFG {
    use crate::ir::cfg::{Edge, EdgeKind};
    let mut edges = Vec::new();
    let blocks = blocks
        .into_iter()
        .enumerate()
        .map(|(id, (stmts, term))| {
            if let Terminator::Branch { then_, else_, .. } = &term {
                edges.extend(
                    [(*then_, EdgeKind::IfTrue), (*else_, EdgeKind::IfFalse)]
                        .map(|(to, kind)| Edge { from: id, to, kind }),
                );
            }
            (id, BasicBlock { id, stmts, term })
        })
        .collect();
    CFG {
        entry: 0,
        blocks,
        edges,
        constructs: true,
    }
}

// ── Expr rewriting ────────────────────────────────────────────────────────────

/// Recursively rewrite `expr`, substituting array-index accesses into state temps:
///   `state_temp[0]` → `StateVal(L)`, `state_temp[1]` → `StateSetter(L)`
fn rewrite_expr(expr: Expr, state_temps: &HashMap<String, HookLabel>) -> Expr {
    match expr {
        Expr::IndexAccess { arr, idx } => match (*arr, *idx) {
            (Expr::Var(v), Expr::Lit(Prim::Int(i))) if state_temps.contains_key(&v) => {
                let &lbl = state_temps.get(&v).unwrap();
                match i {
                    0 => Expr::StateVal(lbl),
                    1 => Expr::StateSetter(lbl),
                    _ => Expr::Lit(Prim::Unit),
                }
            }
            (arr, idx) => Expr::IndexAccess {
                arr: Box::new(rewrite_expr(arr, state_temps)),
                idx: Box::new(rewrite_expr(idx, state_temps)),
            },
        },
        Expr::FieldAccess { obj, field } => Expr::FieldAccess {
            obj: Box::new(rewrite_expr(*obj, state_temps)),
            field,
        },
        Expr::BinOp { op, lhs, rhs } => Expr::BinOp {
            op,
            lhs: Box::new(rewrite_expr(*lhs, state_temps)),
            rhs: Box::new(rewrite_expr(*rhs, state_temps)),
        },
        Expr::UnaryOp { op, arg } => Expr::UnaryOp {
            op,
            arg: Box::new(rewrite_expr(*arg, state_temps)),
        },
        Expr::Call { id, fn_, args } => Expr::Call {
            id,
            fn_: Box::new(rewrite_expr(*fn_, state_temps)),
            args: args
                .into_iter()
                .map(|a| rewrite_expr(a, state_temps))
                .collect(),
        },
        Expr::New {
            id,
            fn_,
            args,
            ctor,
            on_this,
        } => Expr::New {
            id,
            fn_: Box::new(rewrite_expr(*fn_, state_temps)),
            args: args
                .into_iter()
                .map(|a| rewrite_expr(a, state_temps))
                .collect(),
            ctor,
            on_this,
        },
        Expr::ArrayLit {
            id,
            elems,
            arity,
            spread_at,
        } => Expr::ArrayLit {
            id,
            elems: elems
                .into_iter()
                .map(|e| rewrite_expr(e, state_temps))
                .collect(),
            arity,
            spread_at,
        },
        Expr::ObjectLit { id, fields } => Expr::ObjectLit {
            id,
            fields: fields
                .into_iter()
                .map(|(k, v)| (k, rewrite_expr(v, state_temps)))
                .collect(),
        },
        Expr::TSAnnotated(inner) => Expr::TSAnnotated(Box::new(rewrite_expr(*inner, state_temps))),
        other => other,
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{expr::Prim, hooks::HookEntry, stmt::Stmt};
    use crate::lowering::cfg_builder::build_cfg;
    use oxc_allocator::Allocator;
    use oxc_ast::ast::Statement;
    use oxc_parser::{ParseOptions, Parser};
    use oxc_span::SourceType;

    fn parse_and_extract(src: &str) -> (CFG, Vec<HookEntry>) {
        let alloc = Allocator::default();
        let ret = Parser::new(&alloc, src, SourceType::tsx())
            .with_options(ParseOptions::default())
            .parse();
        assert!(
            ret.diagnostics.is_empty(),
            "parse errors: {:?}",
            ret.diagnostics
        );
        let lower = crate::lowering::LowerCtx::empty();
        let mut cfg = ret
            .program
            .body
            .iter()
            .find_map(|s| match s {
                Statement::FunctionDeclaration(f) => f.body.as_ref().map(|b| build_cfg(b, &lower)),
                _ => None,
            })
            .expect("no function found");
        let (hooks, _, _) = extract_hooks(&mut cfg, &ImportCtx::empty(), &lower.ids);
        (cfg, hooks)
    }

    fn entry_stmts(cfg: &CFG) -> &[Stmt] {
        &cfg.blocks[&cfg.entry].stmts
    }

    fn find_let_rhs<'a>(stmts: &'a [Stmt], name: &str) -> Option<&'a Expr> {
        stmts.iter().find_map(|s| match s {
            Stmt::Let { var, rhs, .. } if var == name => Some(rhs),
            _ => None,
        })
    }

    // ── callback bodies ───────────────────────────────────────────────────────

    #[test]
    fn indirect_callback_body_is_the_call_not_unreachable() {
        // `useEffect(handler)` is not an unanalysable hook: the hook *calls*
        // `handler`, so that call is the body. The old fallback handed back an
        // `Unreachable` CFG, claiming the effect did nothing — ⊥ where ⊤ was
        // required, which certified components that loop forever.
        let (_, hooks) = parse_and_extract(
            "function C() { const handler = () => setN(1); useEffect(handler); return <div/>; }",
        );
        let body = hooks
            .iter()
            .find_map(|h| match h {
                HookEntry::Effect { body_cfg, .. } => Some(body_cfg),
                _ => None,
            })
            .expect("expected an Effect entry");
        assert!(
            !matches!(body.blocks[&body.entry].term, Terminator::Unreachable),
            "an indirect callback body must not be unreachable"
        );
        // The call is the body's return: a memo's value, an effect's cleanup.
        assert!(
            matches!(
                &body.blocks[&body.entry].term,
                Terminator::Return(Expr::Call { fn_, .. }, _)
                    if matches!(fn_.as_ref(), Expr::Var(v) if v == "handler")
            ),
            "the body must call and return the callback it was handed: {:?}",
            body.blocks[&body.entry].term
        );
    }

    // ── useState ──────────────────────────────────────────────────────────────

    #[test]
    fn use_state_destructure() {
        let (cfg, hooks) = parse_and_extract(
            "function Counter() { const [n, setN] = useState(0); return <div/>; }",
        );
        assert_eq!(hooks.len(), 1);
        assert!(matches!(
            &hooks[0],
            HookEntry::State {
                label: 0,
                init: Expr::Lit(Prim::Int(0)),
                ..
            }
        ));

        let stmts = entry_stmts(&cfg);
        // Temp var must be gone
        assert!(
            !stmts
                .iter()
                .any(|s| matches!(s, Stmt::Let { var, .. } if var.starts_with("__arr_")))
        );
        assert!(matches!(find_let_rhs(stmts, "n"), Some(Expr::StateVal(0))));
        assert!(matches!(
            find_let_rhs(stmts, "setN"),
            Some(Expr::StateSetter(0))
        ));
    }

    #[test]
    fn use_state_no_destructure() {
        let (cfg, hooks) =
            parse_and_extract("function S() { const pair = useState(42); return <div/>; }");
        assert_eq!(hooks.len(), 1);
        assert!(matches!(
            &hooks[0],
            HookEntry::State {
                label: 0,
                init: Expr::Lit(Prim::Int(42)),
                ..
            }
        ));
        // Kept whole, the result is the pair React returns, not its value
        // (#283), and so is a reducer's.
        let stmts = entry_stmts(&cfg);
        assert_eq!(
            find_let_rhs(stmts, "pair").and_then(Expr::as_state_pair),
            Some(0)
        );
        let (cfg, _) = parse_and_extract(
            "function S() { const r = useReducer((s, a) => s + a, 0); return <div/>; }",
        );
        assert_eq!(
            find_let_rhs(entry_stmts(&cfg), "r").and_then(Expr::as_state_pair),
            Some(0)
        );
    }

    // ── render-evaluated arguments (#193) ───────────────────────────────────

    #[test]
    fn a_call_in_a_hook_argument_stays_a_render_statement_before_the_marker() {
        let (cfg, hooks) = parse_and_extract(
            "function C() { const v = useMemo(() => 1, [f(x)]); return <div/>; }",
        );
        let stmts = entry_stmts(&cfg);
        let call = stmts
            .iter()
            .position(|s| {
                matches!(
                    s,
                    Stmt::Let {
                        rhs: Expr::ArrayLit { .. },
                        ..
                    }
                )
            })
            .expect("the deps list runs in render");
        let marker = stmts
            .iter()
            .position(|s| {
                matches!(
                    s,
                    Stmt::Let {
                        rhs: Expr::MemoVal(0),
                        ..
                    }
                )
            })
            .unwrap();
        assert!(call < marker, "{stmts:?}");
        // The entry keeps the deps as written.
        assert!(
            matches!(&hooks[0], HookEntry::Memo { deps: DepsArg::List(d), .. } if d.len() == 1)
        );
    }

    #[test]
    fn a_custom_hook_receives_its_staged_argument() {
        let (cfg, hooks) =
            parse_and_extract("function C() { const v = useThing(load()); return <div/>; }");
        let HookEntry::Custom { args, .. } = &hooks[0] else {
            panic!("{hooks:?}");
        };
        let [Expr::Var(t)] = args.as_slice() else {
            panic!("{args:?}");
        };
        assert!(
            matches!(find_let_rhs(entry_stmts(&cfg), t), Some(Expr::Call { .. })),
            "the call runs once, in render, bound to what the hook receives"
        );
    }

    #[test]
    fn a_lazy_initializer_runs_on_a_branch_and_the_block_continues_after_it() {
        let (cfg, _) = parse_and_extract(
            "function C() { const [a] = useState(() => 0); if (a) { g(); } return <div/>; }",
        );
        let entry = &cfg.blocks[&cfg.entry];
        let Terminator::Branch { then_, else_, .. } = entry.term else {
            panic!("the entry ends on the mount branch: {:?}", entry.term);
        };
        assert!(matches!(
            cfg.blocks[&then_].stmts.as_slice(),
            [Stmt::ExprStmt(Expr::Call { fn_, .. }, _)] if matches!(**fn_, Expr::FnLit { .. })
        ));
        // The rest of the block — the binding and the `if` — follows the join.
        let join = &cfg.blocks[&else_];
        assert!(matches!(
            find_let_rhs(&join.stmts, "a"),
            Some(Expr::StateVal(0))
        ));
        assert!(matches!(join.term, Terminator::Branch { .. }));
        assert_eq!(cfg.successors(else_).len(), 2, "the `if` edges moved along");
        assert_eq!(cfg.successors(cfg.entry), vec![then_, else_]);
    }

    // ── useEffect ────────────────────────────────────────────────────────────

    #[test]
    fn use_effect_extracted() {
        let (cfg, hooks) = parse_and_extract(
            "function Comp({ n }) { useEffect(() => { document.title = String(n); }, [n]); return <div/>; }",
        );
        assert_eq!(hooks.len(), 1);
        assert!(
            matches!(&hooks[0], HookEntry::Effect { label: 0, deps: DepsArg::List(deps), .. } if deps.len() == 1)
        );
        // useEffect leaves a call-site marker in the entry block
        assert!(
            entry_stmts(&cfg)
                .iter()
                .any(|s| matches!(s, Stmt::ExprStmt(Expr::HookMarker(0, _), _)))
        );
    }

    #[test]
    fn use_effect_no_deps() {
        let (_, hooks) =
            parse_and_extract("function Comp() { useEffect(() => {}); return <div/>; }");
        assert_eq!(hooks.len(), 1);
        assert!(matches!(
            &hooks[0],
            HookEntry::Effect {
                label: 0,
                deps: DepsArg::Absent,
                ..
            }
        ));
    }

    // ── useMemo ───────────────────────────────────────────────────────────────

    #[test]
    fn use_memo_extracted() {
        let (cfg, hooks) = parse_and_extract(
            "function Comp({ x }) { const v = useMemo(() => x * 2, [x]); return <div/>; }",
        );
        assert_eq!(hooks.len(), 1);
        assert!(matches!(
            &hooks[0],
            HookEntry::Memo { label: 0, deps: DepsArg::List(deps), .. } if deps.len() == 1
        ));
        let stmts = entry_stmts(&cfg);
        assert!(matches!(find_let_rhs(stmts, "v"), Some(Expr::MemoVal(0))));
    }

    // ── useCallback ───────────────────────────────────────────────────────────

    #[test]
    fn use_callback_extracted() {
        let (cfg, hooks) = parse_and_extract(
            "function Comp({ onClick }) { const cb = useCallback(() => onClick(), [onClick]); return <div/>; }",
        );
        assert_eq!(hooks.len(), 1);
        assert!(matches!(&hooks[0], HookEntry::Callback { label: 0, .. }));
        let stmts = entry_stmts(&cfg);
        assert!(matches!(
            find_let_rhs(stmts, "cb"),
            Some(Expr::CallbackVal(0))
        ));
    }

    // ── useRef ────────────────────────────────────────────────────────────────

    #[test]
    fn use_ref_extracted() {
        let (cfg, hooks) =
            parse_and_extract("function Comp() { const r = useRef(null); return <div/>; }");
        assert_eq!(hooks.len(), 1);
        assert!(matches!(
            &hooks[0],
            HookEntry::Ref {
                label: 0,
                init: Expr::Lit(Prim::Null),
                ..
            }
        ));
        // useRef result is an opaque call-site marker
        let stmts = entry_stmts(&cfg);
        assert!(matches!(
            find_let_rhs(stmts, "r"),
            Some(Expr::HookMarker(0, _))
        ));
    }

    // ── Custom hook ───────────────────────────────────────────────────────────

    #[test]
    fn custom_hook_extracted() {
        let (cfg, hooks) =
            parse_and_extract("function Comp({ id }) { const data = useData(id); return <div/>; }");
        assert_eq!(hooks.len(), 1);
        assert!(matches!(&hooks[0], HookEntry::Custom { label: 0, name, .. } if name == "useData"));
        let stmts = entry_stmts(&cfg);
        assert!(matches!(
            find_let_rhs(stmts, "data"),
            Some(Expr::HookMarker(0, _))
        ));
    }

    // ── Multiple hooks ────────────────────────────────────────────────────────

    #[test]
    fn multiple_hooks_labeled_in_order() {
        let (cfg, hooks) = parse_and_extract(
            "function App() {
                const [a, setA] = useState(1);
                const [b, setB] = useState(2);
                return <div/>;
            }",
        );
        assert_eq!(hooks.len(), 2);
        assert!(matches!(
            &hooks[0],
            HookEntry::State {
                label: 0,
                init: Expr::Lit(Prim::Int(1)),
                ..
            }
        ));
        assert!(matches!(
            &hooks[1],
            HookEntry::State {
                label: 1,
                init: Expr::Lit(Prim::Int(2)),
                ..
            }
        ));

        let stmts = entry_stmts(&cfg);
        assert!(matches!(find_let_rhs(stmts, "a"), Some(Expr::StateVal(0))));
        assert!(matches!(
            find_let_rhs(stmts, "setA"),
            Some(Expr::StateSetter(0))
        ));
        assert!(matches!(find_let_rhs(stmts, "b"), Some(Expr::StateVal(1))));
        assert!(matches!(
            find_let_rhs(stmts, "setB"),
            Some(Expr::StateSetter(1))
        ));
    }

    // ── React.useState namespace form ─────────────────────────────────────────

    #[test]
    fn namespaced_hook() {
        let (cfg, hooks) = parse_and_extract(
            "function C() { const [v, setV] = React.useState(0); return <div/>; }",
        );
        assert_eq!(hooks.len(), 1);
        assert!(matches!(&hooks[0], HookEntry::State { label: 0, .. }));
        let stmts = entry_stmts(&cfg);
        assert!(matches!(find_let_rhs(stmts, "v"), Some(Expr::StateVal(0))));
        assert!(matches!(
            find_let_rhs(stmts, "setV"),
            Some(Expr::StateSetter(0))
        ));
    }

    // ── extract_handlers ─────────────────────────────────────────────────────

    fn parse_and_extract_with_handlers(src: &str) -> (CFG, Vec<HookEntry>) {
        let alloc = Allocator::default();
        let ret = Parser::new(&alloc, src, SourceType::tsx())
            .with_options(ParseOptions::default())
            .parse();
        assert!(
            ret.diagnostics.is_empty(),
            "parse errors: {:?}",
            ret.diagnostics
        );
        let lower = crate::lowering::LowerCtx::empty();
        let mut cfg = ret
            .program
            .body
            .iter()
            .find_map(|s| match s {
                Statement::FunctionDeclaration(f) => f.body.as_ref().map(|b| build_cfg(b, &lower)),
                _ => None,
            })
            .expect("no function found");
        let (mut hooks, _, mut next_label) =
            extract_hooks(&mut cfg, &ImportCtx::empty(), &lower.ids);
        extract_handlers(&cfg, &mut hooks, &mut next_label);
        (cfg, hooks)
    }

    #[test]
    fn onclick_handler_extracted() {
        let (_, hooks) = parse_and_extract_with_handlers(
            "function Btn() {
                const [n, setN] = useState(0);
                return <button onClick={() => setN(n + 1)}>{n}</button>;
            }",
        );
        // useState is label 0; onClick handler is label 1
        assert_eq!(hooks.len(), 2);
        assert!(matches!(
            &hooks[1],
            HookEntry::Handler { label: 1, event, .. } if event == "click"
        ));
    }

    #[test]
    fn non_fn_event_prop_not_extracted() {
        // onClick={someVar} value is a Var, not FnLit → no Handler entry
        let (_, hooks) = parse_and_extract_with_handlers(
            "function Btn({ onClick }) { return <button onClick={onClick}/>; }",
        );
        assert!(
            hooks
                .iter()
                .all(|h| !matches!(h, HookEntry::Handler { .. }))
        );
    }

    #[test]
    fn multiple_handlers_labeled_in_order() {
        let (_, hooks) = parse_and_extract_with_handlers(
            "function F() {
                return <div onMouseEnter={() => {}} onMouseLeave={() => {}}/>;
            }",
        );
        let handlers: Vec<_> = hooks
            .iter()
            .filter(|h| matches!(h, HookEntry::Handler { .. }))
            .collect();
        assert_eq!(handlers.len(), 2);
        assert!(
            matches!(handlers[0], HookEntry::Handler { label: 0, event, .. } if event == "mouseEnter")
        );
        assert!(
            matches!(handlers[1], HookEntry::Handler { label: 1, event, .. } if event == "mouseLeave")
        );
    }

    #[test]
    fn handler_in_nested_jsx() {
        let (_, hooks) = parse_and_extract_with_handlers(
            "function F() {
                return <div><button onClick={() => {}}/></div>;
            }",
        );
        assert_eq!(
            hooks
                .iter()
                .filter(|h| matches!(h, HookEntry::Handler { .. }))
                .count(),
            1
        );
        assert!(matches!(
            hooks.iter().find(|h| matches!(h, HookEntry::Handler { .. })).unwrap(),
            HookEntry::Handler { event, .. } if event == "click"
        ));
    }

    #[test]
    fn use_prefix_lowercase_is_not_a_hook() {
        // `userStats`/`userKeys.userStats` merely BEGIN with the letters "use";
        // React's rule is `use` + uppercase/digit, so these are plain calls, not
        // hooks. Misclassifying them (old `starts_with("use") && len > 3`)
        // planted a HookMarker inside a ternary arm → spurious conditional-hook.
        let (_, hooks) = parse_and_extract(
            "function F() {
                const a = cond ? userStats(x) : userKeys.userStats(x);
                return <div>{a}</div>;
            }",
        );
        assert!(
            !hooks.iter().any(|h| matches!(h, HookEntry::Custom { .. })),
            "no `use`+lowercase call is a hook: {hooks:?}"
        );

        // Sanity: a real `use`+uppercase call IS still extracted as Custom.
        let (_, hooks) =
            parse_and_extract("function F() { const a = useThing(x); return <div>{a}</div>; }");
        assert!(hooks.iter().any(|h| matches!(h, HookEntry::Custom { .. })));
    }

    #[test]
    fn on_change_event_name() {
        let (_, hooks) = parse_and_extract_with_handlers(
            "function F() { return <input onChange={() => {}}/>; }",
        );
        assert!(matches!(
            hooks.iter().find(|h| matches!(h, HookEntry::Handler { .. })).unwrap(),
            HookEntry::Handler { event, .. } if event == "change"
        ));
    }

    #[test]
    fn handler_labels_continue_after_hooks() {
        // useState gets label 0, handler gets label 1
        let (_, hooks) = parse_and_extract_with_handlers(
            "function F() {
                const [x, setX] = useState(0);
                return <button onClick={() => setX(1)}/>;
            }",
        );
        let handler = hooks
            .iter()
            .find(|h| matches!(h, HookEntry::Handler { .. }))
            .unwrap();
        assert!(matches!(handler, HookEntry::Handler { label: 1, .. }));
    }

    #[test]
    fn handler_span_populated_with_real_line_starts() {
        // Verify that handler spans are non-None when real line_starts are provided.
        // Spans are non-None when real line_starts are provided.
        let src = "function Btn() {\n  return <button onClick={() => {}} />;\n}";
        let alloc = Allocator::default();
        let ret = Parser::new(&alloc, src, SourceType::tsx())
            .with_options(ParseOptions::default())
            .parse();
        assert!(ret.diagnostics.is_empty());
        let mut files = crate::ir::FileTable::default();
        let smap = crate::ir::SourceMap::new(src, files.intern(std::path::Path::new("test.tsx")));
        let lower = crate::lowering::LowerCtx::new(smap, Default::default());
        let mut cfg = ret
            .program
            .body
            .iter()
            .find_map(|s| match s {
                Statement::FunctionDeclaration(f) => f.body.as_ref().map(|b| build_cfg(b, &lower)),
                _ => None,
            })
            .expect("no function found");
        let (mut hooks, _, mut next_label) =
            extract_hooks(&mut cfg, &ImportCtx::empty(), &lower.ids);
        extract_handlers(&cfg, &mut hooks, &mut next_label);
        let handler = hooks
            .iter()
            .find(|h| matches!(h, HookEntry::Handler { .. }))
            .expect("no handler found");
        assert!(
            matches!(handler, HookEntry::Handler { span: Some(_), .. }),
            "handler span must be Some when line_starts is non-empty"
        );
    }

    // ── extract_subscriptions ─────────────────────────────────────────────────

    fn parse_and_extract_with_subscriptions(src: &str) -> (CFG, Vec<HookEntry>) {
        let alloc = Allocator::default();
        let ret = Parser::new(&alloc, src, SourceType::tsx())
            .with_options(ParseOptions::default())
            .parse();
        assert!(
            ret.diagnostics.is_empty(),
            "parse errors: {:?}",
            ret.diagnostics
        );
        let lower = crate::lowering::LowerCtx::empty();
        let mut cfg = ret
            .program
            .body
            .iter()
            .find_map(|s| match s {
                Statement::FunctionDeclaration(f) => f.body.as_ref().map(|b| build_cfg(b, &lower)),
                _ => None,
            })
            .expect("no function found");
        let (mut hooks, _, mut next_label) =
            extract_hooks(&mut cfg, &ImportCtx::empty(), &lower.ids);
        extract_handlers(&cfg, &mut hooks, &mut next_label);
        extract_subscriptions(&mut hooks, &mut next_label);
        (cfg, hooks)
    }

    #[test]
    fn addeventlistener_inline_fnlit_extracted() {
        let (_, hooks) = parse_and_extract_with_subscriptions(
            "function C() {
                const [count, setCount] = useState(0);
                useEffect(() => {
                    document.addEventListener('click', () => setCount(count + 1));
                }, [count]);
                return <div/>;
            }",
        );
        let handlers: Vec<_> = hooks
            .iter()
            .filter(|h| matches!(h, HookEntry::Handler { .. }))
            .collect();
        assert_eq!(handlers.len(), 1);
        assert!(matches!(
            handlers[0],
            HookEntry::Handler { event, .. } if event == "click"
        ));
    }

    #[test]
    fn subscription_labels_continue_after_hooks() {
        // useState=0, useEffect=1, subscription handler=2
        let (_, hooks) = parse_and_extract_with_subscriptions(
            "function C() {
                const [n, setN] = useState(0);
                useEffect(() => {
                    window.addEventListener('resize', () => setN(1));
                }, []);
                return <div/>;
            }",
        );
        let handler = hooks
            .iter()
            .find(|h| matches!(h, HookEntry::Handler { .. }))
            .expect("no handler found");
        assert!(matches!(handler, HookEntry::Handler { label: 2, event, .. } if event == "resize"));
    }

    #[test]
    fn addeventlistener_var_event_not_extracted() {
        // Dynamic event name (Var) → acceptable FN, no handler emitted.
        let (_, hooks) = parse_and_extract_with_subscriptions(
            "function C() {
                useEffect(() => {
                    document.addEventListener(eventName, () => {});
                }, []);
                return <div/>;
            }",
        );
        assert!(
            hooks
                .iter()
                .all(|h| !matches!(h, HookEntry::Handler { .. }))
        );
    }

    #[test]
    fn addeventlistener_var_callback_not_extracted() {
        // Callback is a Var, not FnLit → acceptable FN, no handler emitted.
        let (_, hooks) = parse_and_extract_with_subscriptions(
            "function C() {
                useEffect(() => {
                    document.addEventListener('click', handler);
                }, []);
                return <div/>;
            }",
        );
        assert!(
            hooks
                .iter()
                .all(|h| !matches!(h, HookEntry::Handler { .. }))
        );
    }

    #[test]
    fn multiple_subscriptions_both_extracted() {
        let (_, hooks) = parse_and_extract_with_subscriptions(
            "function C() {
                const [n, setN] = useState(0);
                useEffect(() => {
                    window.addEventListener('mousedown', () => setN(1));
                    window.addEventListener('mouseup', () => setN(0));
                }, []);
                return <div/>;
            }",
        );
        let handlers: Vec<_> = hooks
            .iter()
            .filter(|h| matches!(h, HookEntry::Handler { .. }))
            .collect();
        assert_eq!(handlers.len(), 2);
    }

    #[test]
    fn nested_addeventlistener_in_callback_not_extracted() {
        // addEventListener inside a FnLit body (setTimeout callback) → FnLit is a leaf,
        // not recursed, so the inner addEventListener is not extracted.
        let (_, hooks) = parse_and_extract_with_subscriptions(
            "function C() {
                useEffect(() => {
                    setTimeout(() => {
                        document.addEventListener('click', () => {});
                    }, 100);
                }, []);
                return <div/>;
            }",
        );
        assert!(
            hooks
                .iter()
                .all(|h| !matches!(h, HookEntry::Handler { .. }))
        );
    }

    // ── useReducer ────────────────────────────────────────────────────────────

    #[test]
    fn use_reducer_destructure() {
        let (cfg, hooks) = parse_and_extract(
            "function C() {
                const [state, dispatch] = useReducer(reducer, { count: 0 });
                return <div/>;
            }",
        );
        assert_eq!(hooks.len(), 1);
        assert!(matches!(&hooks[0], HookEntry::State { label: 0, .. }));
        let stmts = entry_stmts(&cfg);
        assert!(matches!(
            find_let_rhs(stmts, "state"),
            Some(Expr::StateVal(0))
        ));
        assert!(matches!(
            find_let_rhs(stmts, "dispatch"),
            Some(Expr::StateSetter(0))
        ));
    }

    /// A hook's import source and resolved file describe the *call*, so an
    /// array-destructured one keeps them. Gating them on the binding meant
    /// `const [a, setA] = useStore(sel)` — the ordinary zustand and
    /// react-router shape — kept neither, and the `(file, name)` registry
    /// lookup fell back to a first match on the bare name.
    #[test]
    fn array_destructured_custom_hook_keeps_its_provenance() {
        let src = "function C() { const [p, setP] = useSearchParams(); return <div/>; }";
        let alloc = Allocator::default();
        let ret = Parser::new(&alloc, src, SourceType::tsx())
            .with_options(ParseOptions::default())
            .parse();
        let lower = crate::lowering::LowerCtx::empty();
        let mut cfg = ret
            .program
            .body
            .iter()
            .find_map(|s| match s {
                Statement::FunctionDeclaration(f) => f.body.as_ref().map(|b| build_cfg(b, &lower)),
                _ => None,
            })
            .expect("no function found");

        let origins = HashMap::from([(
            "useSearchParams".to_string(),
            HookOrigin::File {
                file: PathBuf::from("/pkg/react-router/index.ts"),
                specifier: "react-router".to_string(),
                imported: "useSearchParams".to_string(),
                default: false,
            },
        )]);
        let names = HashSet::new();
        let ctx = ImportCtx {
            origins: &origins,
            react_ns: &names,
            local_hooks: &names,
            receivers: ImportCtx::no_receivers(),
            current_file: None,
            bound: ImportCtx::unbound(),
            scoped: None,
        };
        let (hooks, _, _) = extract_hooks(&mut cfg, &ctx, &lower.ids);

        let HookEntry::Custom {
            import_source,
            resolved_file,
            binding,
            ..
        } = &hooks[0]
        else {
            panic!("expected a custom hook, got {:?}", hooks[0]);
        };
        assert_eq!(import_source.as_deref(), Some("react-router"));
        assert_eq!(
            resolved_file.as_deref(),
            Some(std::path::Path::new("/pkg/react-router/index.ts"))
        );
        // The receiver is a lowering temp (`__arr_N`), never a source name.
        assert_eq!(*binding, None, "a temp is not a binding");
    }

    /// #412: each host `ref` is a commit effect, no handler. The deps of a
    /// named `ref` are the `ref` and what holds the element mounted; a
    /// literal, an element a closure builds or a component element receives
    /// has none.
    #[test]
    fn a_host_ref_is_a_commit_effect_with_its_mount_deps() {
        let commits = |src: &str| -> Vec<Option<Vec<String>>> {
            let (cfg, mut hooks) = parse_and_extract(src);
            let mut next = hooks.len() as HookLabel;
            extract_handlers(&cfg, &mut hooks, &mut next);
            assert!(
                !hooks.iter().any(|h| matches!(h, HookEntry::Handler { .. })),
                "a host `ref` is no handler: {src}"
            );
            extract_ref_commits(&cfg, &mut hooks, &mut next);
            hooks
                .iter()
                .filter_map(|h| match h {
                    HookEntry::Effect {
                        deps,
                        host_ref: true,
                        ..
                    } => Some(
                        deps.list()
                            .map(|l| l.as_slice().iter().map(|e| format!("{e:?}")).collect()),
                    ),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(
            commits("function A() { return <div ref={(el) => f(el)} />; }"),
            vec![None]
        );
        let named = commits("function A() { return <div ref={setEl} />; }");
        assert_eq!(named.len(), 1);
        assert_eq!(named[0].as_ref().map(Vec::len), Some(1), "{named:?}");
        let guarded =
            commits("function A() { return <p>{open && <div key={k} ref={setEl} />}</p>; }");
        let deps = guarded[0].as_ref().expect("a deps list");
        assert!(deps.iter().any(|d| d.contains("\"open\"")), "{deps:?}");
        assert!(deps.iter().any(|d| d.contains("\"k\"")), "{deps:?}");
        for src in [
            "function A() { return <ul>{xs.map((x) => <li ref={setEl} />)}</ul>; }",
            "function A() { return <Box><div ref={setEl} /></Box>; }",
        ] {
            assert_eq!(commits(src), vec![None], "{src}");
        }
        // A spread may bring a `ref` (React 19's prop).
        assert_eq!(
            commits("function A(p) { return <input {...p} />; }").len(),
            1
        );
    }
}
