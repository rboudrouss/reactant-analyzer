//! One CFG-splice primitive, shared by utility inlining and custom-hook
//! expansion (ADR-020, Thème 1). Grafting a callee's whole CFG into a caller
//! at a call site is subtle — fresh block ids, a join block for the post-call
//! statements, edge maintenance, and rewriting `Return` into a jump that binds
//! the result — and used to exist in two divergent copies. The hook copy only
//! concatenated the callee's *entry* block, silently dropping every other block
//! (a multi-block hook body lost its reads and effects → false negative).
//!
//! # Alpha-renaming
//!
//! The abstract environment is a single flat namespace keyed by variable name,
//! so a callee local `data` would clobber a caller `data` once spliced in. To
//! keep the splice hygienic, every variable *bound* inside the callee (its
//! params and every `let` target) is renamed to a fresh `name#salt`. So is any
//! *free* variable of the callee that the caller happens to bind: a callee's
//! free name resolves in the callee's own module scope and can never mean a
//! local of its caller (#141). Free names the caller does not bind are left
//! untouched — several are recognised by name downstream. Renaming is
//! capture-aware: descending into a nested `FnLit` drops that closure's own
//! params from the active map (they shadow), matching [`crate::ir::free_vars`].
//!
//! # Return forwarding
//!
//! A callee that returns a literal the caller destructures —
//! `const [v, setV] = useSlot()`, `const { v, inc } = useCounter()` — hands
//! back its members, not a container: each member is bound to a name of its
//! own and the caller's `[k]` / `.f` reads become reads of that name (#185).
//! The setter, slot value or closure then reaches the caller as an ordinary
//! alias, which every consumer already follows. See `ReturnForwarding` for the
//! shapes it covers and why the rewrite is exact.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::ir::{
    cfg::{BasicBlock, CFG, Edge, EdgeKind, Terminator},
    expr::Expr,
    hooks::HookEntry,
    stmt::{MemberKey, Stmt},
    types::{BlockId, ExprId, Var},
};

/// The callee side of a splice: what to graft in and how to bind it.
///
/// - `params`/`args` are zipped into `let param = arg;` bindings prepended to
///   the callee's entry block (extra params or args are ignored, as in JS).
/// - `bound_var` receives the callee's `Return(e)` value (`Some` for
///   `let x = f(..)`, `None` for a bare `f(..);`, which discards the value but still
///   evaluates the expression).
/// - `rename` maps each callee-bound variable to its fresh name (build it with
///   [`callee_rename_map`]). It must be built from the *same* params and body,
///   and — for a hook whose effect/memo/callback bodies capture render-scope
///   locals — the identical map must also be applied to those sub-hook bodies
///   (via [`rename_vars_cfg`]) so captures stay linked to the renamed binding.
///
/// `callee` must already have its `HookLabel`s remapped (see
/// [`crate::ir::remap::remap_cfg`]) when it carries hook slots; the splice only
/// renumbers `BlockId`s and alpha-renames variables.
pub struct Splice<'a> {
    pub callee: CFG,
    pub params: &'a [Var],
    pub args: &'a [Expr],
    pub bound_var: Option<&'a Var>,
    pub rename: &'a HashMap<Var, Var>,
    /// Every call of the callee in the program is one the analysis splices
    /// ([`crate::engine::HookRegistry::spliced_only`]): an argument this
    /// call omits is `undefined` here, and no call it does not see binds the
    /// formal to anything else (#296).
    pub every_call_spliced: bool,
}

/// The first allocation site of an [`Expr::Arguments`] a body binds (a rest
/// parameter, `arguments`), if it binds one: the lowering emits it only as a
/// `let`'s right-hand side.
fn arguments_of(blocks: &std::collections::BTreeMap<BlockId, BasicBlock>) -> Option<ExprId> {
    blocks
        .values()
        .flat_map(|b| &b.stmts)
        .filter_map(|s| match s {
            Stmt::Let {
                rhs: Expr::Arguments { id, .. },
                ..
            } => Some(*id),
            _ => None,
        })
        .min()
}

/// The temp the splice binds the argument at `index` to, unique to the graft
/// whose first [`Expr::Arguments`] is at `site`.
fn argument_temp(site: ExprId, index: usize) -> Var {
    format!("__arg{}_{index}", site.0)
}

/// Bind each argument no parameter takes (`unbound`, from position `first`)
/// to its temp — a spread's source, whose entries the array literal spreads —
/// and return the hand-off of them through the temps, each evaluated once.
fn bind_unbound(
    unbound: &[Expr],
    first: usize,
    site: ExprId,
    span: Option<crate::ir::SourceRange>,
) -> (Vec<Stmt>, Vec<Expr>) {
    unbound
        .iter()
        .enumerate()
        .map(|(k, arg)| {
            let temp = argument_temp(site, first + k);
            let (rhs, handed) = match arg {
                Expr::Spread(inner) => (
                    (**inner).clone(),
                    Expr::Spread(Box::new(Expr::Var(temp.clone()))),
                ),
                other => (other.clone(), Expr::Var(temp.clone())),
            };
            let bind = Stmt::Let {
                var: temp,
                rhs,
                span,
            };
            (bind, handed)
        })
        .unzip()
}

/// The array literal of the call's arguments from position `from` on, which
/// an inlined body's [`Expr::Arguments`] is (#324): a parameter's argument
/// read through the parameter, which holds it where the lowering binds the
/// array, before any default; any other through its temp; a spread's
/// entries at any position from there on. When a spread precedes `from`,
/// every argument from the spread on may sit there. `id` is the array's
/// allocation site, `site` the graft's temps'.
fn arguments_literal(args: &[Expr], params: &[Var], from: usize, site: ExprId, id: ExprId) -> Expr {
    let start = from.min(Expr::positional_args(args).len());
    let mut elems = Vec::new();
    let mut spread_at = Vec::new();
    for (i, arg) in args.iter().enumerate().skip(start) {
        if matches!(arg, Expr::Spread(_)) {
            spread_at.push(elems.len());
        }
        elems.push(Expr::Var(match params.get(i) {
            Some(p) => p.clone(),
            None => argument_temp(site, i),
        }));
    }
    let entries = elems.len() - spread_at.len();
    let arity = match spread_at.is_empty() {
        true => crate::ir::hooks::Arity::Exact(entries),
        false => crate::ir::hooks::Arity::AtLeast(entries),
    };
    Expr::ArrayLit {
        id,
        elems,
        arity,
        spread_at,
    }
}

/// Splice `splice.callee` into `caller`, replacing the call statement located
/// at `(block_id, stmt_idx)`.
///
/// Returns the half-open `BlockId` range the callee's blocks landed in (the
/// join block just past it belongs to the caller), or `None` when the splice
/// was skipped — the recorded pair every caller needs for provenance
/// (ADR-027 §4: an unrecorded splice would let `must_direct_write` certify a
/// wrapper-mediated write as caller-authored).
pub fn splice_callee_into_cfg(
    caller: &mut CFG,
    block_id: BlockId,
    stmt_idx: usize,
    splice: Splice<'_>,
) -> Option<std::ops::Range<BlockId>> {
    let Splice {
        callee,
        params,
        args,
        bound_var,
        rename,
        every_call_spliced,
    } = splice;
    // 1. Alpha-rename callee-bound variables (params + locals) to fresh names.
    let CFG {
        entry: callee_entry_orig,
        blocks: callee_block_map,
        edges: callee_edges,
        constructs: _,
    } = rename_vars_cfg(callee, rename);
    let renamed_params: Vec<Var> = params.iter().map(|p| rename_one(rename, p)).collect();

    // 1b. Both preconditions, checked before anything is mutated. Step 6 used
    //     to bail here instead — after the caller's block had already been split
    //     and its terminator replaced with `Unreachable`, so the bail left the
    //     caller truncated: `post` dropped, the original terminator lost, and
    //     no assertion or rollback to say so. Either way the splice is skipped;
    //     the difference is that the caller now survives it intact.
    if !callee_block_map.contains_key(&callee_entry_orig) {
        return None; // headless callee: nothing to graft
    }
    if !caller.blocks.contains_key(&block_id) {
        return None; // the call site named a block that is not there
    }

    // 2. Split the caller block at the call site: `pre` stays, the call stmt is
    //    dropped, `post` moves to a fresh join block.
    let block = caller.blocks.get_mut(&block_id).unwrap();
    let mut post: Vec<Stmt> = block.stmts.split_off(stmt_idx);
    // Everything the splice *synthesises* — the param bindings, and the
    // assignment a callee `Return` becomes — executes here, at the call site,
    // which is what inlining means. That is their position; without it they
    // had none, and every finding a rule anchored on one reported no line
    // (#131). The callee's own statements keep their own spans, so a finding
    // inside the utility still names the utility.
    let call_span = post.first().and_then(Stmt::span);
    if !post.is_empty() {
        post.remove(0); // the call statement itself
    }
    let old_term = std::mem::replace(&mut block.term, Terminator::Unreachable);

    // 3. Fresh block-id allocation (offset past the caller's highest id).
    let block_offset: BlockId = caller
        .blocks
        .keys()
        .copied()
        .max()
        .map(|m| m + 1)
        .unwrap_or(0);
    let join_block_id: BlockId = block_offset + callee_block_map.len();

    // 4. Param-binding prefix: `let renamed_param = arg;` (args are caller-side,
    //    never renamed), for the arguments whose position is known. One from
    //    the first spread on may reach any parameter from there on, or none
    //    (`arguments`): it is evaluated and handed to code the analysis does
    //    not see, as an unknown callee's argument is (#254), and those
    //    parameters are left unbound, as past the last argument.
    let positional = Expr::positional_args(args);
    let mut param_lets: Vec<Stmt> = renamed_params
        .iter()
        .zip(positional.iter())
        .map(|(p, a)| Stmt::Let {
            var: p.clone(),
            rhs: a.clone(),
            span: call_span,
        })
        .collect();
    let bound = positional.len().min(renamed_params.len());
    // A parameter no argument of this call reaches is `undefined`, which its
    // default, if any, then replaces (#296); a call the analysis does not
    // splice may bind it to anything, which leaves it unknown.
    if every_call_spliced && !args.iter().any(|a| matches!(a.peel_ts(), Expr::Spread(_))) {
        param_lets.extend(renamed_params[bound..].iter().map(|p| Stmt::Let {
            var: p.clone(),
            rhs: Expr::Lit(crate::ir::expr::Prim::Unit),
            span: call_span,
        }));
    }
    let mut callee_block_map = callee_block_map;
    // A spliced call is a plain one (a utility, a hook, by name): it binds
    // no receiver, so the `this` the callee's preamble binds is ⊤ (#338),
    // not a receiver the body it lands in was called with.
    for block in callee_block_map.values_mut() {
        for stmt in &mut block.stmts {
            if let Stmt::Let { rhs, .. } = stmt
                && matches!(rhs, Expr::Var(v) if v == crate::ir::expr::RECEIVER)
            {
                *rhs = Expr::SummaryVal(crate::ir::expr::SummaryValue::Top);
            }
        }
    }
    let unbound: Vec<Expr> = match arguments_of(&callee_block_map) {
        // The callee binds its arguments (a rest parameter, `arguments`,
        // #324): each unbound one is evaluated once, into a temp the array
        // literals they stand for read, which is all that receives it
        // (#435). A spread still hands off its source, whose iterator the
        // call runs.
        Some(id) => {
            let (temps, unbound) = bind_unbound(&args[bound..], bound, id, call_span);
            param_lets.extend(temps);
            let params = &renamed_params[..bound];
            for block in callee_block_map.values_mut() {
                for stmt in &mut block.stmts {
                    if let Stmt::Let { rhs, .. } = stmt
                        && let Expr::Arguments { id: at, from } = *rhs
                    {
                        *rhs = arguments_literal(args, params, from, id, at);
                    }
                }
            }
            unbound
                .into_iter()
                .filter(|arg| matches!(arg, Expr::Spread(_)))
                .collect()
        }
        // A body that binds no `arguments` and no rest parameter reads no
        // argument past its parameters (ECMA-262 §10.2.11
        // FunctionDeclarationInstantiation: only they and an arguments object
        // are bound): one at a known position is evaluated, as the call
        // evaluates it, and nothing receives it (#419). From the first
        // spread on, an argument may still reach a parameter.
        None => {
            for arg in &args[bound..positional.len()] {
                param_lets.push(Stmt::ExprStmt(arg.clone(), call_span));
            }
            args[positional.len()..].to_vec()
        }
    };
    if !unbound.is_empty() {
        // A hand-off the source does not spell, whose value is discarded:
        // the synthetic call site.
        param_lets.push(Stmt::ExprStmt(
            Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::SummaryVal(crate::ir::expr::SummaryValue::Top)),
                args: unbound,
            },
            call_span,
        ));
    }

    // 5. Offset callee blocks; rewrite each `Return(e)` into
    //    `[bound_var = e;] Jump(join)`. A returned literal destructured by the
    //    caller has its members forwarded (see [`ReturnForwarding`]).
    let forwarding = bound_var.and_then(|temp| ReturnForwarding::of(temp, &callee_block_map));
    let mut callee_blocks: Vec<(BlockId, BasicBlock)> = callee_block_map
        .into_iter()
        .map(|(bid, block)| (bid + block_offset, block))
        .collect();
    let mut return_blocks: Vec<BlockId> = Vec::new();
    for (new_id, block) in callee_blocks.iter_mut() {
        block.id = *new_id;
        if let (Some(fw), Terminator::Return(ret, _)) = (&forwarding, &mut block.term) {
            block.stmts.extend(fw.hoist(ret, call_span));
        }
        block.term = match std::mem::replace(&mut block.term, Terminator::Unreachable) {
            Terminator::Jump(t) => Terminator::Jump(t + block_offset),
            Terminator::Branch {
                cond,
                then_,
                else_,
                span,
                chain_link,
            } => Terminator::Branch {
                cond,
                then_: then_ + block_offset,
                else_: else_ + block_offset,
                span,
                chain_link,
            },
            Terminator::Return(ret, _) => {
                if let Some(var) = bound_var {
                    // A `Let`, like the call statement it replaces: the
                    // variable is bound here, and an `Assign` without a `Let`
                    // is the IR's spelling of a write to an outer binding
                    // (see `bound_vars`), which this is not.
                    block.stmts.push(Stmt::Let {
                        var: var.clone(),
                        rhs: ret,
                        // The binding runs at the call site, not at the
                        // callee's `return`.
                        span: call_span,
                    });
                } else {
                    // A bare `f(..);` discards the value, not the evaluation:
                    // JavaScript runs `return set(n + 1)` before handing control
                    // back, so its effects stay (#174).
                    block.stmts.push(Stmt::ExprStmt(ret, call_span));
                }
                return_blocks.push(*new_id);
                Terminator::Jump(join_block_id)
            }
            // Stays severed on purpose: `Unreachable` now means only what its
            // name says — control does not continue (a `throw`, a stray
            // `break`). A callee that merely falls off the end carries an
            // explicit `Return(undefined)` from lowering and is handled by the
            // arm above. Wiring `throw` to the join instead would invent a path
            // that reaches the caller's exit without passing through the
            // callee's hooks, which promoted a guard-throw custom hook
            // (`if (!ctx) throw …; useOptimistic(…)`) to an **Error**-tier
            // `conditional-hook` — a false positive at the certain tier.
            Terminator::Unreachable => Terminator::Unreachable,
        };
    }

    // 6. Prepend param-binding Lets to the callee's entry block. Present by
    //    step 1b — the caller is already half-rewritten here, so this cannot be
    //    a bail-out point.
    let callee_entry = callee_entry_orig + block_offset;
    let (_, entry) = callee_blocks
        .iter_mut()
        .find(|(id, _)| *id == callee_entry)
        .expect("callee entry block, checked before the caller was touched");
    let mut new_stmts = param_lets;
    new_stmts.extend(std::mem::take(&mut entry.stmts));
    entry.stmts = new_stmts;

    // 7. Insert callee blocks into the caller CFG.
    for (id, block) in callee_blocks {
        caller.blocks.insert(id, block);
    }
    // 8. The original block now jumps to the callee entry.
    caller.blocks.get_mut(&block_id).unwrap().term = Terminator::Jump(callee_entry);
    // 9. The join block carries the post-call stmts and the caller's old terminator.
    caller.blocks.insert(
        join_block_id,
        BasicBlock {
            id: join_block_id,
            stmts: post,
            term: old_term,
        },
    );

    // 10. Edge maintenance (CFG::successors/predecessors read `edges`, so the
    //     spliced blocks must be wired in or the engine skips them). Kinds are
    //     preserved (Back drives widening, IfTrue/IfFalse drive narrowing).
    //  a) Caller's original out-edges now leave the join block.
    for edge in caller.edges.iter_mut() {
        if edge.from == block_id {
            edge.from = join_block_id;
        }
    }
    //  b) Original block → callee entry.
    caller.edges.push(Edge {
        from: block_id,
        to: callee_entry,
        kind: EdgeKind::Unconditional,
    });
    //  c) Callee-internal edges, offset (kinds preserved).
    for edge in callee_edges {
        caller.edges.push(Edge {
            from: edge.from + block_offset,
            to: edge.to + block_offset,
            kind: edge.kind,
        });
    }
    //  d) Each rewritten Return → join.
    for ret_block in return_blocks {
        caller.edges.push(Edge {
            from: ret_block,
            to: join_block_id,
            kind: EdgeKind::Unconditional,
        });
    }

    // 11. The caller's destructuring reads of a forwarded member now read the
    //     member's own name.
    if let Some(fw) = &forwarding {
        fw.rewrite_reads(caller);
    }

    // A splice rewrites blocks, terminators and edges at once; a target left
    // without its edge is code the worklist never enters, and nothing else in
    // the pipeline would report it.
    debug_assert!(
        caller.validate().is_ok(),
        "splice left the caller malformed: {}",
        caller.validate().unwrap_err()
    );
    Some(block_offset..join_block_id)
}

/// Is `var` a destructuring temp — the name lowering binds the source of
/// `const [a, b] = rhs` / `const { a } = rhs` to before it reads each element
/// off it (`__arr_{offset}` / `__obj_{offset}`, salted or not; the prefix is
/// load-bearing, ADR-020 item 11)? A member forwarded out of one is not.
pub fn is_destructuring_temp(var: &str) -> bool {
    (var.starts_with("__arr_") || var.starts_with("__obj_")) && !var.contains(FORWARD_MARK)
}

/// Separates a destructuring temp from a member forwarded out of it
/// (`__arr_7.1`, `__obj_7.setV`). A JS identifier never contains it, so a
/// forwarded name is never a source name, and the `__` prefix keeps it out of
/// every display name.
const FORWARD_MARK: char = '.';

/// The members of a callee's returned literal, forwarded to the caller's
/// destructuring (#185).
///
/// `const [v, setV] = useSlot()` lowers to `let __arr_N = useSlot()` then
/// `let v = __arr_N[0]; let setV = __arr_N[1]`. Spliced, the temp is bound to
/// the hook's `return [v#s, setV#s]`, a container, and every consumer that
/// follows a setter, a slot or a function by name (`bind_rhs`, the alias
/// passes, `binding_of`) stops at the member read. Forwarding binds each
/// member of the literal to a name of its own, in source order, right before
/// the literal (which then reads those names), and rewrites `__arr_N[k]` /
/// `__obj_N.f` in the caller to that name — an ordinary alias.
///
/// Exact, not an approximation: the temp is a lowering name nothing can
/// reassign or write a member of, so on every path its `[k]` is the value the
/// literal put there, the one bound to the member's name on that same path.
/// It applies only when every `return` of the callee is such a literal, all of
/// one kind, and a key is forwarded only when every return has it. An array
/// with a spread or an elision is refused (an index no longer names one
/// element); an object forwards only the members after its last spread, which
/// no spread can overwrite — the spread's own entries are unmodelled anyway.
struct ReturnForwarding {
    temp: Var,
    keys: ForwardedKeys,
}

enum ForwardedKeys {
    /// Indices `0..n`.
    Array(usize),
    Object(HashSet<String>),
}

impl ReturnForwarding {
    fn of(temp: &Var, callee: &std::collections::BTreeMap<BlockId, BasicBlock>) -> Option<Self> {
        if !is_destructuring_temp(temp) {
            return None;
        }
        let mut keys: Option<ForwardedKeys> = None;
        for block in callee.values() {
            let Terminator::Return(ret, _) = &block.term else {
                continue;
            };
            let here = match ret.peel_ts() {
                Expr::ArrayLit {
                    elems,
                    arity,
                    spread_at,
                    ..
                } if spread_at.is_empty() && arity.exact() == Some(elems.len()) => {
                    ForwardedKeys::Array(elems.len())
                }
                Expr::ObjectLit { fields, .. } => ForwardedKeys::Object(
                    crate::ir::expr::members_after_last_spread(fields)
                        .iter()
                        .map(|(k, _)| k.clone())
                        .collect(),
                ),
                _ => return None,
            };
            keys = Some(match (keys, here) {
                (None, here) => here,
                (Some(ForwardedKeys::Array(a)), ForwardedKeys::Array(b)) => {
                    ForwardedKeys::Array(a.min(b))
                }
                (Some(ForwardedKeys::Object(a)), ForwardedKeys::Object(b)) => {
                    ForwardedKeys::Object(a.intersection(&b).cloned().collect())
                }
                _ => return None,
            });
        }
        keys.map(|keys| ReturnForwarding {
            temp: temp.clone(),
            keys,
        })
    }

    fn member_name(&self, key: &str) -> Var {
        format!("{}{FORWARD_MARK}{key}", self.temp)
    }

    /// Bind every member of the returned literal `ret` to its name, in source
    /// order, and make the literal read the names. Every member, forwarded or
    /// not: binding only some would run them before the rest.
    fn hoist(&self, ret: &mut Expr, span: Option<crate::ir::SourceRange>) -> Vec<Stmt> {
        fn peel_ts_mut(e: &mut Expr) -> &mut Expr {
            match e {
                Expr::TSAnnotated(inner) => peel_ts_mut(inner),
                other => other,
            }
        }
        let members: Vec<(String, &mut Expr)> = match peel_ts_mut(ret) {
            Expr::ArrayLit { elems, .. } => elems
                .iter_mut()
                .enumerate()
                .map(|(i, e)| (i.to_string(), e))
                .collect(),
            Expr::ObjectLit { fields, .. } => {
                fields.iter_mut().map(|(k, e)| (k.clone(), e)).collect()
            }
            _ => return Vec::new(),
        };
        members
            .into_iter()
            .map(|(key, member)| {
                let var = self.member_name(&key);
                let rhs = std::mem::replace(member, Expr::Var(var.clone()));
                Stmt::Let { var, rhs, span }
            })
            .collect()
    }

    /// The forwarded name `expr` reads, when it is `temp[k]` / `temp.f` of a
    /// forwarded key.
    fn forwarded_read(&self, expr: &Expr) -> Option<Var> {
        match (expr, &self.keys) {
            (Expr::IndexAccess { arr, idx }, ForwardedKeys::Array(n)) => match (&**arr, &**idx) {
                (Expr::Var(v), Expr::Lit(crate::ir::Prim::Int(k)))
                    if *v == self.temp && usize::try_from(*k).is_ok_and(|k| k < *n) =>
                {
                    Some(self.member_name(&k.to_string()))
                }
                _ => None,
            },
            (Expr::FieldAccess { obj, field }, ForwardedKeys::Object(keys)) => match &**obj {
                Expr::Var(v) if *v == self.temp && keys.contains(field) => {
                    Some(self.member_name(field))
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// Rewrite every forwarded member read in `cfg`. Closures are not entered:
    /// lowering reads a destructuring temp only in the statements right after
    /// it, never from a nested function, and a spliced closure may hold an
    /// unrelated temp of the same offset from another file.
    fn rewrite_reads(&self, cfg: &mut CFG) {
        fn rewrite(fw: &ReturnForwarding, e: &mut Expr) {
            if let Some(name) = fw.forwarded_read(e) {
                *e = Expr::Var(name);
                return;
            }
            e.for_each_child_mut(&mut |c| rewrite(fw, c));
        }
        for block in cfg.blocks.values_mut() {
            block.for_each_expr_mut(&mut |e| rewrite(self, e));
        }
    }
}

/// Every variable bound inside `cfg`: `params` plus every `let` target.
/// Assignments to variables never `let`-bound are left out — those are writes
/// to an outer/free binding, not locals.
pub fn bound_vars(cfg: &CFG, params: &[Var]) -> HashSet<Var> {
    let mut bound: HashSet<Var> = params.iter().cloned().collect();
    for block in cfg.blocks.values() {
        for stmt in &block.stmts {
            if let Stmt::Let { var, .. } = stmt {
                bound.insert(var.clone());
            }
        }
    }
    bound
}

/// Fresh-name map for the variables a splice must rename: everything bound
/// inside `cfg`, plus any *free* variable of `cfg` or of its `hooks` that
/// `caller_bound` also binds.
///
/// The bound half keeps the splice hygienic — a callee local `data` must not
/// clobber a caller `data` in the flat abstract environment.
///
/// The free half is lexical scoping (#141). A callee's free variable resolves
/// in the **callee's** module scope: its imports, its module consts. It can
/// never mean a local of whatever function happens to call it. Leaving those
/// names untouched let the caller capture them, and the capture is silent and
/// wrong in both directions — twenty's `useOpenAskAiPageInSidePanel` reads a
/// `t` it imports from `@lingui/core/macro`, a module binding that cannot
/// change between renders, and inlining it into a component holding
/// `const { t } = useLingui()` made 208 corpus rows claim the import was a
/// hook value that belonged in a deps array.
///
/// Only *colliding* free names are renamed, not all of them. A free name the
/// caller does not bind is still the callee's own, and several of them are
/// recognised by name downstream — `fetch`, `console`, a sibling utility the
/// registry resolves — so renaming those wholesale would trade this false
/// positive for a false negative. When the caller does bind the name, the two
/// are provably different bindings and the callee's must be isolated; that it
/// then resolves to nothing is correct, and a free variable resolving to
/// nothing is already silent.
///
/// `salt` must be unique per splice within the final CFG so two splices of the
/// same callee don't produce colliding fresh names.
pub fn callee_rename_map(
    cfg: &CFG,
    hooks: &[HookEntry],
    params: &[Var],
    salt: u32,
    caller_bound: &HashSet<Var>,
) -> HashMap<Var, Var> {
    let mut rename: HashSet<Var> = bound_vars(cfg, params);
    // `hooks` matters: by this point a `useCallback` in the callee is a
    // `HookEntry` with its own body CFG and only a marker left in `cfg`, so the
    // names it reads — the ones most likely to be captured — are not in `cfg`
    // at all. The same rename map is applied to those sub-bodies, so it has to
    // be built from them too.
    // So are the expressions an entry holds at its call (a `useReducer`'s
    // reducer, an initial value, deps, a nested hook's arguments): a reducer
    // the callee's file defines is not a local of the caller's (#356).
    let bodies = std::iter::once(cfg).chain(hooks.iter().filter_map(|h| h.body_cfg()));
    let mut free: HashSet<Var> = HashSet::new();
    for body in bodies {
        free.extend(crate::ir::free_vars::compute_free_vars(body));
    }
    for e in hooks.iter().flat_map(HookEntry::call_exprs) {
        crate::ir::free_vars::collect_used_vars(e, &mut free);
    }
    for name in free {
        if !rename.contains(&name) && caller_bound.contains(&name) {
            rename.insert(name);
        }
    }
    rename
        .into_iter()
        .map(|v| {
            let fresh = format!("{v}#{salt}");
            (v, fresh)
        })
        .collect()
}

fn rename_one(ren: &HashMap<Var, Var>, v: &Var) -> Var {
    ren.get(v).cloned().unwrap_or_else(|| v.clone())
}

/// Character separating a spliced callee-local's source name from its unique
/// salt (`count#3`). A JS identifier never contains it, so it unambiguously
/// marks a variable alpha-renamed by [`splice_callee_into_cfg`].
pub const SPLICE_MARK: char = '#';

/// Rename every occurrence (binding site and read) of a bound variable in `cfg`.
pub fn rename_vars_cfg(cfg: CFG, ren: &HashMap<Var, Var>) -> CFG {
    if ren.is_empty() {
        return cfg;
    }
    let blocks = cfg
        .blocks
        .into_iter()
        .map(|(id, block)| {
            let stmts = block
                .stmts
                .into_iter()
                .map(|s| rename_vars_stmt(s, ren))
                .collect();
            let term = rename_vars_term(block.term, ren);
            (
                id,
                BasicBlock {
                    id: block.id,
                    stmts,
                    term,
                },
            )
        })
        .collect();
    CFG {
        entry: cfg.entry,
        blocks,
        edges: cfg.edges,
        constructs: cfg.constructs,
    }
}

fn rename_vars_stmt(stmt: Stmt, ren: &HashMap<Var, Var>) -> Stmt {
    match stmt {
        Stmt::Let { var, rhs, span } => Stmt::Let {
            var: rename_one(ren, &var),
            rhs: rename_vars_expr(rhs, ren),
            span,
        },
        Stmt::Assign { var, rhs, span } => Stmt::Assign {
            var: rename_one(ren, &var),
            rhs: rename_vars_expr(rhs, ren),
            span,
        },
        Stmt::MemberWrite {
            id,
            obj,
            key,
            rhs,
            span,
        } => Stmt::MemberWrite {
            id,
            obj: rename_vars_expr(obj, ren),
            key: match key {
                MemberKey::Field(f) => MemberKey::Field(f),
                MemberKey::Index(idx) => MemberKey::Index(rename_vars_expr(idx, ren)),
            },
            rhs: rename_vars_expr(rhs, ren),
            span,
        },
        Stmt::ExprStmt(e, span) => Stmt::ExprStmt(rename_vars_expr(e, ren), span),
    }
}

fn rename_vars_term(term: Terminator, ren: &HashMap<Var, Var>) -> Terminator {
    match term {
        Terminator::Return(e, span) => Terminator::Return(rename_vars_expr(e, ren), span),
        Terminator::Branch {
            cond,
            then_,
            else_,
            span,
            chain_link,
        } => Terminator::Branch {
            cond: rename_vars_expr(cond, ren),
            then_,
            else_,
            span,
            chain_link,
        },
        t @ (Terminator::Jump(_) | Terminator::Unreachable) => t,
    }
}

fn rename_vars_expr(expr: Expr, ren: &HashMap<Var, Var>) -> Expr {
    match expr {
        Expr::Var(v) => Expr::Var(rename_one(ren, &v)),
        Expr::FnLit {
            id,
            params,
            body_cfg,
        } => {
            // The closure's own params shadow same-named callee locals.
            let inner = without(ren, &params);
            let owned = Arc::try_unwrap(body_cfg).unwrap_or_else(|a| (*a).clone());
            Expr::FnLit {
                id,
                params,
                body_cfg: Arc::new(rename_vars_cfg(owned, &inner)),
            }
        }
        Expr::ObjectLit { id, fields } => Expr::ObjectLit {
            id,
            fields: fields
                .into_iter()
                .map(|(k, v)| (k, rename_vars_expr(v, ren)))
                .collect(),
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
                .map(|e| rename_vars_expr(e, ren))
                .collect(),
            arity,
            spread_at,
        },
        Expr::FieldAccess { obj, field } => Expr::FieldAccess {
            obj: Box::new(rename_vars_expr(*obj, ren)),
            field,
        },
        Expr::IndexAccess { arr, idx } => Expr::IndexAccess {
            arr: Box::new(rename_vars_expr(*arr, ren)),
            idx: Box::new(rename_vars_expr(*idx, ren)),
        },
        Expr::BinOp { op, lhs, rhs } => Expr::BinOp {
            op,
            lhs: Box::new(rename_vars_expr(*lhs, ren)),
            rhs: Box::new(rename_vars_expr(*rhs, ren)),
        },
        Expr::UnaryOp { op, arg } => Expr::UnaryOp {
            op,
            arg: Box::new(rename_vars_expr(*arg, ren)),
        },
        Expr::Call { id, fn_, args } => Expr::Call {
            id,
            fn_: Box::new(rename_vars_expr(*fn_, ren)),
            args: args.into_iter().map(|a| rename_vars_expr(a, ren)).collect(),
        },
        // A class's construction body reads the names of the class's own
        // scope, which no splice renames.
        Expr::New {
            id,
            fn_,
            args,
            ctor,
            on_this,
        } => Expr::New {
            id,
            fn_: Box::new(rename_vars_expr(*fn_, ren)),
            args: args.into_iter().map(|a| rename_vars_expr(a, ren)).collect(),
            ctor,
            on_this,
        },
        Expr::CompApp {
            name,
            props,
            span,
            origin,
            value,
        } => Expr::CompApp {
            name,
            props: Box::new(rename_vars_expr(*props, ren)),
            span,
            origin,
            value: value.map(|v| Box::new(rename_vars_expr(*v, ren))),
        },
        Expr::NativeElem {
            tag,
            props,
            children,
            span,
            prop_spans,
        } => Expr::NativeElem {
            tag,
            props: Box::new(rename_vars_expr(*props, ren)),
            children: children
                .into_iter()
                .map(|c| rename_vars_expr(c, ren))
                .collect(),
            span,
            prop_spans,
        },
        Expr::TSAnnotated(inner) => Expr::TSAnnotated(Box::new(rename_vars_expr(*inner, ren))),
        Expr::Spread(inner) => Expr::Spread(Box::new(rename_vars_expr(*inner, ren))),
        leaf @ (Expr::Lit(_)
        | Expr::Arguments { .. }
        | Expr::StateVal(_)
        | Expr::StateSetter(_)
        | Expr::MemoVal(_)
        | Expr::CallbackVal(_)
        | Expr::HookMarker(..)
        | Expr::SummaryVal(_)) => leaf,
    }
}

fn without(ren: &HashMap<Var, Var>, params: &[Var]) -> HashMap<Var, Var> {
    ren.iter()
        .filter(|(k, _)| !params.contains(k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// Apply an alpha-rename map to every expression a hook entry captures from the
/// enclosing (callee render) scope. Mirrors [`crate::ir::remap::remap_hooks`]
/// but rewrites variable names instead of hook labels: when a custom hook is
/// spliced and its render locals are renamed, its effect/memo/callback bodies
/// must rename the *same* captures or they desync from the binding. A
/// `Callback`'s own params shadow, so they are excluded inside its body.
pub fn rename_hook_entry(entry: HookEntry, ren: &HashMap<Var, Var>) -> HookEntry {
    if ren.is_empty() {
        return entry;
    }
    match entry {
        HookEntry::State {
            label,
            init,
            reducer,
            span,
        } => HookEntry::State {
            label,
            init: rename_vars_expr(init, ren),
            reducer: reducer.map(|r| rename_vars_expr(r, ren)),
            span,
        },
        HookEntry::Ref { label, init, span } => HookEntry::Ref {
            label,
            init: rename_vars_expr(init, ren),
            span,
        },
        HookEntry::Effect {
            label,
            body_cfg,
            deps,
            span,
            host_ref,
        } => HookEntry::Effect {
            label,
            body_cfg: rename_vars_cfg(body_cfg, ren),
            deps: deps.map_exprs(|e| rename_vars_expr(e, ren)),
            span,
            host_ref,
        },
        HookEntry::Memo {
            label,
            body_cfg,
            deps,
            span,
        } => HookEntry::Memo {
            label,
            body_cfg: rename_vars_cfg(body_cfg, ren),
            deps: deps.map_exprs(|e| rename_vars_expr(e, ren)),
            span,
        },
        HookEntry::Callback {
            label,
            body_cfg,
            params,
            literal,
            deps,
            span,
        } => {
            // Deps are evaluated in the render scope (full map); the body scope
            // shadows its own params.
            let inner = without(ren, &params);
            HookEntry::Callback {
                label,
                body_cfg: rename_vars_cfg(body_cfg, &inner),
                params,
                literal,
                deps: deps.map_exprs(|e| rename_vars_expr(e, ren)),
                span,
            }
        }
        HookEntry::Handler {
            label,
            event,
            body_cfg,
            params,
            span,
            dom_event,
            element,
        } => {
            // The body scope shadows its own params, as a callback's does.
            let inner = without(ren, &params);
            HookEntry::Handler {
                label,
                event,
                body_cfg: rename_vars_cfg(body_cfg, &inner),
                params,
                span,
                dom_event,
                element,
            }
        }
        HookEntry::Custom {
            label,
            name,
            args,
            deps,
            binding,
            import_source,
            resolved_file,
            callee,
            span,
        } => HookEntry::Custom {
            label,
            name,
            args: args.into_iter().map(|e| rename_vars_expr(e, ren)).collect(),
            deps: deps.map_exprs(|e| rename_vars_expr(e, ren)),
            binding: binding.map(|b| rename_one(ren, &b)),
            import_source,
            resolved_file,
            callee,
            span,
        },
    }
}

// ── Variable → expression substitution ────────────────────────────────────────

/// Substitute variable *reads* with expressions, capture-aware. Unlike
/// `rename_vars_expr` this never touches binding sites — it is the honest,
/// exhaustive replacement for the old hand-rolled `subst_vars` that dropped
/// every composite expression through an `other => other` arm (so a param
/// nested in `useState({x: param})` or `useState(() => param)` never resolved).
pub fn subst_vars_expr(expr: Expr, subst: &HashMap<Var, Expr>) -> Expr {
    if subst.is_empty() {
        return expr;
    }
    match expr {
        Expr::Var(v) => subst.get(&v).cloned().unwrap_or(Expr::Var(v)),
        Expr::FnLit {
            id,
            params,
            body_cfg,
        } => {
            let inner: HashMap<Var, Expr> = subst
                .iter()
                .filter(|(k, _)| !params.contains(k))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let owned = Arc::try_unwrap(body_cfg).unwrap_or_else(|a| (*a).clone());
            Expr::FnLit {
                id,
                params,
                body_cfg: Arc::new(subst_vars_cfg(owned, &inner)),
            }
        }
        Expr::ObjectLit { id, fields } => Expr::ObjectLit {
            id,
            fields: fields
                .into_iter()
                .map(|(k, v)| (k, subst_vars_expr(v, subst)))
                .collect(),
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
                .map(|e| subst_vars_expr(e, subst))
                .collect(),
            arity,
            spread_at,
        },
        Expr::FieldAccess { obj, field } => Expr::FieldAccess {
            obj: Box::new(subst_vars_expr(*obj, subst)),
            field,
        },
        Expr::IndexAccess { arr, idx } => Expr::IndexAccess {
            arr: Box::new(subst_vars_expr(*arr, subst)),
            idx: Box::new(subst_vars_expr(*idx, subst)),
        },
        Expr::BinOp { op, lhs, rhs } => Expr::BinOp {
            op,
            lhs: Box::new(subst_vars_expr(*lhs, subst)),
            rhs: Box::new(subst_vars_expr(*rhs, subst)),
        },
        Expr::UnaryOp { op, arg } => Expr::UnaryOp {
            op,
            arg: Box::new(subst_vars_expr(*arg, subst)),
        },
        Expr::Call { id, fn_, args } => Expr::Call {
            id,
            fn_: Box::new(subst_vars_expr(*fn_, subst)),
            args: args
                .into_iter()
                .map(|a| subst_vars_expr(a, subst))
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
            fn_: Box::new(subst_vars_expr(*fn_, subst)),
            args: args
                .into_iter()
                .map(|a| subst_vars_expr(a, subst))
                .collect(),
            ctor,
            on_this,
        },
        Expr::CompApp {
            name,
            props,
            span,
            origin,
            value,
        } => Expr::CompApp {
            name,
            props: Box::new(subst_vars_expr(*props, subst)),
            span,
            origin,
            value: value.map(|v| Box::new(subst_vars_expr(*v, subst))),
        },
        Expr::NativeElem {
            tag,
            props,
            children,
            span,
            prop_spans,
        } => Expr::NativeElem {
            tag,
            props: Box::new(subst_vars_expr(*props, subst)),
            children: children
                .into_iter()
                .map(|c| subst_vars_expr(c, subst))
                .collect(),
            span,
            prop_spans,
        },
        Expr::TSAnnotated(inner) => Expr::TSAnnotated(Box::new(subst_vars_expr(*inner, subst))),
        Expr::Spread(inner) => Expr::Spread(Box::new(subst_vars_expr(*inner, subst))),
        leaf @ (Expr::Lit(_)
        | Expr::Arguments { .. }
        | Expr::StateVal(_)
        | Expr::StateSetter(_)
        | Expr::MemoVal(_)
        | Expr::CallbackVal(_)
        | Expr::HookMarker(..)
        | Expr::SummaryVal(_)) => leaf,
    }
}

fn subst_vars_cfg(cfg: CFG, subst: &HashMap<Var, Expr>) -> CFG {
    let blocks = cfg
        .blocks
        .into_iter()
        .map(|(id, block)| {
            let stmts = block
                .stmts
                .into_iter()
                .map(|s| match s {
                    Stmt::Let { var, rhs, span } => Stmt::Let {
                        var,
                        rhs: subst_vars_expr(rhs, subst),
                        span,
                    },
                    Stmt::Assign { var, rhs, span } => Stmt::Assign {
                        var,
                        rhs: subst_vars_expr(rhs, subst),
                        span,
                    },
                    Stmt::MemberWrite {
                        id,
                        obj,
                        key,
                        rhs,
                        span,
                    } => Stmt::MemberWrite {
                        id,
                        obj: subst_vars_expr(obj, subst),
                        key: match key {
                            MemberKey::Field(f) => MemberKey::Field(f),
                            MemberKey::Index(idx) => MemberKey::Index(subst_vars_expr(idx, subst)),
                        },
                        rhs: subst_vars_expr(rhs, subst),
                        span,
                    },
                    Stmt::ExprStmt(e, span) => Stmt::ExprStmt(subst_vars_expr(e, subst), span),
                })
                .collect();
            let term = match block.term {
                Terminator::Return(e, span) => Terminator::Return(subst_vars_expr(e, subst), span),
                Terminator::Branch {
                    cond,
                    then_,
                    else_,
                    span,
                    chain_link,
                } => Terminator::Branch {
                    cond: subst_vars_expr(cond, subst),
                    then_,
                    else_,
                    span,
                    chain_link,
                },
                t @ (Terminator::Jump(_) | Terminator::Unreachable) => t,
            };
            (
                id,
                BasicBlock {
                    id: block.id,
                    stmts,
                    term,
                },
            )
        })
        .collect();
    CFG {
        entry: cfg.entry,
        blocks,
        edges: cfg.edges,
        constructs: cfg.constructs,
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::expr::MarkerVal;
    use crate::ir::expr::Prim;
    use crate::ir::types::ExprId;
    use std::sync::Arc;

    fn one_block(id: BlockId, stmts: Vec<Stmt>, term: Terminator) -> (BlockId, BasicBlock) {
        (id, BasicBlock { id, stmts, term })
    }

    fn let_(var: &str, rhs: Expr) -> Stmt {
        Stmt::Let {
            var: var.to_string(),
            rhs,
            span: None,
        }
    }

    /// Caller CFG: single block `[stmts]` returning unit (the splice replaces
    /// the call at index 0).
    fn caller(stmts: Vec<Stmt>) -> CFG {
        let mut blocks = std::collections::BTreeMap::new();
        let (id, b) = one_block(0, stmts, Terminator::Return(Expr::Lit(Prim::Unit), None));
        blocks.insert(id, b);
        CFG {
            entry: 0,
            blocks,
            edges: vec![],
            constructs: true,
        }
    }

    fn all_stmts(cfg: &CFG) -> Vec<&Stmt> {
        cfg.blocks.values().flat_map(|b| b.stmts.iter()).collect()
    }

    /// A free name a hook entry reads at its call — `useReducer`'s reducer, a
    /// nested hook's argument — is the callee's, renamed away from a local
    /// of the caller like a free name of its body (#356, #141); one the
    /// caller does not bind keeps its name.
    #[test]
    fn a_free_name_an_entry_reads_at_its_call_is_isolated_from_the_caller() {
        use crate::ir::hooks::{DepsArg, HookEntry};
        let hooks = vec![
            HookEntry::State {
                label: 0,
                init: Expr::Lit(Prim::Int(0)),
                reducer: Some(Expr::Var("reducer".into())),
                span: None,
            },
            HookEntry::Custom {
                label: 1,
                name: "useInner".into(),
                args: vec![Expr::Var("step".into()), Expr::Var("other".into())],
                deps: DepsArg::Absent,
                binding: None,
                import_source: None,
                resolved_file: None,
                callee: Default::default(),
                span: None,
            },
        ];
        let callee = caller(vec![]);
        let bound: HashSet<Var> = ["reducer", "step"].iter().map(|s| s.to_string()).collect();
        let rename = callee_rename_map(&callee, &hooks, &[], 5, &bound);
        assert_eq!(rename.get("reducer").map(String::as_str), Some("reducer#5"));
        assert_eq!(rename.get("step").map(String::as_str), Some("step#5"));
        assert!(!rename.contains_key("other"), "{rename:?}");
    }

    /// A parameter no argument reaches is bound to `undefined`, a local of
    /// the splice its default then replaces, not a free name (#296), when
    /// every call of the callee is spliced; past a spread no position is
    /// known, and a call no splice sees may pass it: it stays unbound.
    #[test]
    fn a_parameter_no_argument_reaches_is_undefined_when_every_call_is_spliced() {
        let x = "x".to_string();
        let params = ["a".to_string(), "b".to_string()];
        let lets_of = |args: &[Expr], every_call_spliced: bool| {
            let mut caller = caller(vec![let_("x", Expr::HookMarker(0, MarkerVal::Unknown))]);
            splice_callee_into_cfg(
                &mut caller,
                0,
                0,
                Splice {
                    callee: super::tests::caller(vec![]),
                    params: &params,
                    args,
                    bound_var: Some(&x),
                    rename: &HashMap::new(),
                    every_call_spliced,
                },
            );
            all_stmts(&caller)
                .into_iter()
                .filter_map(|s| match s {
                    Stmt::Let { var, rhs, .. } if params.contains(var) => {
                        Some(format!("{var} = {rhs:?}"))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let one = format!("a = {:?}", Expr::Lit(Prim::Int(1)));
        assert_eq!(
            lets_of(&[Expr::Lit(Prim::Int(1))], true),
            vec![one.clone(), format!("b = {:?}", Expr::Lit(Prim::Unit))]
        );
        assert_eq!(lets_of(&[Expr::Lit(Prim::Int(1))], false), vec![one]);
        assert!(lets_of(&[Expr::Spread(Box::new(Expr::Var("xs".into())))], true).is_empty());
    }

    /// A callee whose entry block is missing is not spliceable — and bailing
    /// out used to happen *after* the caller had been split and its terminator
    /// replaced with `Unreachable`, dropping the post-call statements and the
    /// caller's own exit with no assertion and no rollback.
    #[test]
    fn a_headless_callee_leaves_the_caller_untouched() {
        let callee = CFG {
            entry: 3, // no such block
            blocks: std::collections::BTreeMap::new(),
            edges: vec![],
            constructs: true,
        };
        let x = "x".to_string();
        let mut caller = caller(vec![
            let_("x", Expr::HookMarker(0, MarkerVal::Unknown)),
            let_("after", Expr::Lit(Prim::Int(1))),
        ]);
        let before = format!("{caller:?}");

        splice_callee_into_cfg(
            &mut caller,
            0,
            0,
            Splice {
                callee,
                params: &[],
                args: &[],
                bound_var: Some(&x),
                rename: &HashMap::new(),
                every_call_spliced: true,
            },
        );

        assert_eq!(
            format!("{caller:?}"),
            before,
            "a skipped splice must not mutate the caller at all"
        );
        assert!(caller.validate().is_ok(), "{:?}", caller.validate());
    }

    /// The same guarantee for the other precondition: a call site naming a
    /// block the caller does not have.
    #[test]
    fn a_missing_call_site_block_leaves_the_caller_untouched() {
        let mut cblocks = std::collections::BTreeMap::new();
        let (id, b) = one_block(0, vec![], Terminator::Return(Expr::Lit(Prim::Unit), None));
        cblocks.insert(id, b);
        let callee = CFG {
            entry: 0,
            blocks: cblocks,
            edges: vec![],
            constructs: true,
        };
        let mut caller = caller(vec![let_("x", Expr::HookMarker(0, MarkerVal::Unknown))]);
        let before = format!("{caller:?}");

        splice_callee_into_cfg(
            &mut caller,
            42,
            0,
            Splice {
                callee,
                params: &[],
                args: &[],
                bound_var: None,
                rename: &HashMap::new(),
                every_call_spliced: true,
            },
        );

        assert_eq!(format!("{caller:?}"), before);
    }

    #[test]
    fn alpha_renames_locals_and_binds_return() {
        // callee: `let a = 1; return a`  spliced as `let x = callee()`.
        let mut cblocks = std::collections::BTreeMap::new();
        let (id, b) = one_block(
            0,
            vec![let_("a", Expr::Lit(Prim::Int(1)))],
            Terminator::Return(Expr::Var("a".into()), None),
        );
        cblocks.insert(id, b);
        let callee = CFG {
            entry: 0,
            blocks: cblocks,
            edges: vec![],
            constructs: true,
        };
        let rename = callee_rename_map(&callee, &[], &[], 7, &HashSet::new());
        let x = "x".to_string();
        let mut caller = caller(vec![let_("x", Expr::HookMarker(0, MarkerVal::Unknown))]);
        splice_callee_into_cfg(
            &mut caller,
            0,
            0,
            Splice {
                callee,
                params: &[],
                args: &[],
                bound_var: Some(&x),
                rename: &rename,
                every_call_spliced: true,
            },
        );
        let stmts = all_stmts(&caller);
        // The callee local `a` was alpha-renamed to `a#7`.
        assert!(
            stmts
                .iter()
                .any(|s| matches!(s, Stmt::Let { var, .. } if var == "a#7")),
            "callee local `a` should be renamed to `a#7`: {stmts:?}"
        );
        // The return value is bound to the caller variable `x`, by a `Let`:
        // the call statement it replaces was one.
        assert!(
            stmts.iter().any(|s| matches!(
                s,
                Stmt::Let { var, rhs: Expr::Var(v), .. } if var == "x" && v == "a#7"
            )),
            "return should bind `let x = a#7`: {stmts:?}"
        );
    }

    #[test]
    fn caller_local_of_same_name_is_not_clobbered() {
        // callee local `x` must not collide with the caller's own `x`.
        let mut cblocks = std::collections::BTreeMap::new();
        let (id, b) = one_block(
            0,
            vec![let_("x", Expr::Lit(Prim::Int(9)))],
            Terminator::Return(Expr::Var("x".into()), None),
        );
        cblocks.insert(id, b);
        let callee = CFG {
            entry: 0,
            blocks: cblocks,
            edges: vec![],
            constructs: true,
        };
        let rename = callee_rename_map(&callee, &[], &[], 3, &HashSet::new());
        assert_eq!(rename.get("x").map(String::as_str), Some("x#3"));
    }

    #[test]
    fn every_callee_block_and_edge_is_spliced() {
        // Two-block callee (entry jumps to block 1); both must survive, unlike
        // the old entry-only graft.
        let mut cblocks = std::collections::BTreeMap::new();
        let (i0, b0) = one_block(
            0,
            vec![let_("a", Expr::Lit(Prim::Int(1)))],
            Terminator::Jump(1),
        );
        let (i1, b1) = one_block(
            1,
            vec![let_("b", Expr::Lit(Prim::Int(2)))],
            Terminator::Return(Expr::Var("b".into()), None),
        );
        cblocks.insert(i0, b0);
        cblocks.insert(i1, b1);
        let callee = CFG {
            entry: 0,
            blocks: cblocks,
            edges: vec![Edge {
                from: 0,
                to: 1,
                kind: EdgeKind::Unconditional,
            }],
            constructs: true,
        };
        let rename = callee_rename_map(&callee, &[], &[], 1, &HashSet::new());
        let mut caller = caller(vec![Stmt::ExprStmt(
            Expr::HookMarker(0, MarkerVal::Unknown),
            None,
        )]);
        let before_blocks = caller.blocks.len();
        splice_callee_into_cfg(
            &mut caller,
            0,
            0,
            Splice {
                callee,
                params: &[],
                args: &[],
                bound_var: None,
                rename: &rename,
                every_call_spliced: true,
            },
        );
        // 1 original block + 2 callee blocks + 1 join = original + 3.
        assert_eq!(caller.blocks.len(), before_blocks + 3);
        let stmts = all_stmts(&caller);
        assert!(
            stmts
                .iter()
                .any(|s| matches!(s, Stmt::Let { var, .. } if var == "b#1")),
            "the callee's NON-entry block must be spliced (multi-block FN): {stmts:?}"
        );
        // The internal callee edge is preserved (kept for widening/narrowing).
        assert!(
            !caller.edges.is_empty(),
            "spliced blocks must be wired into `edges`"
        );
    }

    #[test]
    fn params_bind_args_under_fresh_names() {
        // callee(p): return p; spliced with arg `Lit(5)` → `let p#2 = 5`.
        let mut cblocks = std::collections::BTreeMap::new();
        let (id, b) = one_block(0, vec![], Terminator::Return(Expr::Var("p".into()), None));
        cblocks.insert(id, b);
        let callee = CFG {
            entry: 0,
            blocks: cblocks,
            edges: vec![],
            constructs: true,
        };
        let params = vec!["p".to_string()];
        let rename = callee_rename_map(&callee, &[], &params, 2, &HashSet::new());
        let args = vec![Expr::Lit(Prim::Int(5))];
        let out = "out".to_string();
        let mut caller = caller(vec![let_("out", Expr::HookMarker(0, MarkerVal::Unknown))]);
        splice_callee_into_cfg(
            &mut caller,
            0,
            0,
            Splice {
                callee,
                params: &params,
                args: &args,
                bound_var: Some(&out),
                rename: &rename,
                every_call_spliced: true,
            },
        );
        let stmts = all_stmts(&caller);
        assert!(
            stmts.iter().any(|s| matches!(
                s,
                Stmt::Let { var, rhs: Expr::Lit(Prim::Int(5)), .. } if var == "p#2"
            )),
            "param should bind `p#2 = 5`: {stmts:?}"
        );
    }

    #[test]
    fn subst_vars_expr_descends_into_composites() {
        // The old hand-rolled subst dropped ObjectLit/Call via `other => other`.
        // The exhaustive version must substitute inside them.
        let mut subst = HashMap::new();
        subst.insert("p".to_string(), Expr::Lit(Prim::Int(42)));
        let expr = Expr::ObjectLit {
            id: ExprId(0),
            fields: vec![(
                "k".to_string(),
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("f".into())),
                    args: vec![Expr::Var("p".into())],
                },
            )],
        };
        let out = subst_vars_expr(expr, &subst);
        let Expr::ObjectLit { fields, .. } = out else {
            panic!("expected ObjectLit");
        };
        let Expr::Call { args, .. } = &fields[0].1 else {
            panic!("expected Call");
        };
        assert!(
            matches!(&args[0], Expr::Lit(Prim::Int(42))),
            "param `p` nested in ObjectLit→Call must be substituted: {:?}",
            args[0]
        );
    }

    // ── Return forwarding (#185) ─────────────────────────────────────────────

    fn arr(elems: Vec<Expr>) -> Expr {
        let n = elems.len();
        Expr::ArrayLit {
            id: ExprId(50),
            elems,
            arity: crate::ir::hooks::Arity::Exact(n),
            spread_at: vec![],
        }
    }

    fn obj(fields: Vec<(&str, Expr)>) -> Expr {
        Expr::ObjectLit {
            id: ExprId(51),
            fields: fields
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
        }
    }

    fn var(v: &str) -> Expr {
        Expr::Var(v.to_string())
    }

    /// A callee binding `v` and `setV`, then returning each of `rets` on its
    /// own path (a branch on the free `c` when there are two), spliced at
    /// `let <temp> = marker` followed by `reads`. Returns the caller.
    fn splice_returning(rets: Vec<Expr>, temp: &str, reads: Vec<Stmt>) -> CFG {
        let mut cblocks = std::collections::BTreeMap::new();
        let prelude = vec![
            let_("v", Expr::Lit(Prim::Int(0))),
            let_("setV", Expr::StateSetter(0)),
        ];
        let mut edges = vec![];
        if let [only] = rets.as_slice() {
            let (id, b) = one_block(0, prelude, Terminator::Return(only.clone(), None));
            cblocks.insert(id, b);
        } else {
            let (id, b) = one_block(
                0,
                prelude,
                Terminator::Branch {
                    cond: var("c"),
                    then_: 1,
                    else_: 2,
                    span: None,
                    chain_link: false,
                },
            );
            cblocks.insert(id, b);
            for (i, ret) in rets.into_iter().enumerate() {
                let (id, b) = one_block(i + 1, vec![], Terminator::Return(ret, None));
                cblocks.insert(id, b);
                edges.push(Edge {
                    from: 0,
                    to: i + 1,
                    kind: if i == 0 {
                        EdgeKind::IfTrue
                    } else {
                        EdgeKind::IfFalse
                    },
                });
            }
        }
        let callee = CFG {
            entry: 0,
            blocks: cblocks,
            edges,
            constructs: true,
        };
        let rename = callee_rename_map(&callee, &[], &[], 4, &HashSet::new());
        let temp = temp.to_string();
        let mut stmts = vec![let_(&temp, Expr::HookMarker(0, MarkerVal::Unknown))];
        stmts.extend(reads);
        let mut caller = caller(stmts);
        splice_callee_into_cfg(
            &mut caller,
            0,
            0,
            Splice {
                callee,
                params: &[],
                args: &[],
                bound_var: Some(&temp),
                rename: &rename,
                every_call_spliced: true,
            },
        );
        assert!(caller.validate().is_ok(), "{:?}", caller.validate());
        caller
    }

    fn index(temp: &str, k: i32) -> Expr {
        Expr::IndexAccess {
            arr: Box::new(var(temp)),
            idx: Box::new(Expr::Lit(Prim::Int(k))),
        }
    }

    fn field(temp: &str, f: &str) -> Expr {
        Expr::FieldAccess {
            obj: Box::new(var(temp)),
            field: f.to_string(),
        }
    }

    /// `let <name> = <rhs>` among the caller's statements, rhs as a string.
    fn bound_to(cfg: &CFG, name: &str) -> Vec<String> {
        all_stmts(cfg)
            .into_iter()
            .filter_map(|s| match s {
                Stmt::Let { var, rhs, .. } if var == name => Some(format!("{rhs:?}")),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_returned_tuple_forwards_each_member_to_the_destructuring() {
        let caller = splice_returning(
            vec![arr(vec![var("v"), var("setV")])],
            "__arr_9",
            vec![
                let_("s0", index("__arr_9", 0)),
                let_("setS0", index("__arr_9", 1)),
            ],
        );
        assert_eq!(
            bound_to(&caller, "setS0"),
            vec![format!("{:?}", var("__arr_9.1"))]
        );
        assert_eq!(
            bound_to(&caller, "s0"),
            vec![format!("{:?}", var("__arr_9.0"))]
        );
        assert_eq!(
            bound_to(&caller, "__arr_9.1"),
            vec![format!("{:?}", var("setV#4"))]
        );
        // The container stays, reading the members' names.
        assert_eq!(
            bound_to(&caller, "__arr_9"),
            vec![format!(
                "{:?}",
                arr(vec![var("__arr_9.0"), var("__arr_9.1")])
            )]
        );
    }

    #[test]
    fn a_returned_object_forwards_each_member_to_the_destructuring() {
        let caller = splice_returning(
            vec![obj(vec![("v", var("v")), ("setV", var("setV"))])],
            "__obj_3#2",
            vec![let_("set", field("__obj_3#2", "setV"))],
        );
        assert_eq!(
            bound_to(&caller, "set"),
            vec![format!("{:?}", var("__obj_3#2.setV"))]
        );
        assert_eq!(
            bound_to(&caller, "__obj_3#2.setV"),
            vec![format!("{:?}", var("setV#4"))]
        );
    }

    #[test]
    fn every_return_binds_the_members_on_its_own_path() {
        let caller = splice_returning(
            vec![
                arr(vec![var("v"), var("setV")]),
                arr(vec![Expr::Lit(Prim::Int(1)), var("setV")]),
            ],
            "__arr_9",
            vec![let_("setS0", index("__arr_9", 1))],
        );
        assert_eq!(bound_to(&caller, "__arr_9.1").len(), 2);
        assert_eq!(bound_to(&caller, "__arr_9").len(), 2);
        assert_eq!(
            bound_to(&caller, "setS0"),
            vec![format!("{:?}", var("__arr_9.1"))]
        );
    }

    #[test]
    fn a_key_missing_from_one_return_is_not_forwarded() {
        let caller = splice_returning(
            vec![
                obj(vec![("v", var("v")), ("setV", var("setV"))]),
                obj(vec![("v", var("v"))]),
            ],
            "__obj_3",
            vec![
                let_("set", field("__obj_3", "setV")),
                let_("x", field("__obj_3", "v")),
            ],
        );
        assert_eq!(
            bound_to(&caller, "set"),
            vec![format!("{:?}", field("__obj_3", "setV"))]
        );
        assert_eq!(
            bound_to(&caller, "x"),
            vec![format!("{:?}", var("__obj_3.v"))]
        );
    }

    #[test]
    fn an_object_spread_forwards_only_the_members_after_it() {
        let caller = splice_returning(
            vec![obj(vec![
                ("v", var("v")),
                ("...7", var("rest")),
                ("setV", var("setV")),
            ])],
            "__obj_3",
            vec![
                let_("set", field("__obj_3", "setV")),
                let_("x", field("__obj_3", "v")),
            ],
        );
        assert_eq!(
            bound_to(&caller, "set"),
            vec![format!("{:?}", var("__obj_3.setV"))]
        );
        // `v` may have been overwritten by the spread: still a member read.
        assert_eq!(
            bound_to(&caller, "x"),
            vec![format!("{:?}", field("__obj_3", "v"))]
        );
        // The spread's argument is evaluated in its place, before `setV`.
        let names: Vec<&str> = all_stmts(&caller)
            .into_iter()
            .filter_map(|s| match s {
                Stmt::Let { var, .. } if var.starts_with("__obj_3.") => Some(var.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(names, ["__obj_3.v", "__obj_3....7", "__obj_3.setV"]);
    }

    #[test]
    fn no_forwarding_without_a_literal_a_temp_or_an_exact_shape() {
        let read = || vec![let_("set", index("__arr_9", 1))];
        let untouched = format!("{:?}", index("__arr_9", 1));
        let spread = Expr::ArrayLit {
            id: ExprId(50),
            elems: vec![var("v"), var("setV")],
            arity: crate::ir::hooks::Arity::AtLeast(1),
            spread_at: vec![0],
        };
        let elision = Expr::ArrayLit {
            id: ExprId(50),
            elems: vec![var("v"), var("setV")],
            arity: crate::ir::hooks::Arity::Exact(3),
            spread_at: vec![],
        };
        for ret in [var("v"), spread, elision] {
            let caller = splice_returning(vec![ret.clone()], "__arr_9", read());
            assert_eq!(bound_to(&caller, "set"), vec![untouched.clone()], "{ret:?}");
        }
        // Two kinds of literal: nothing is forwarded.
        let mixed = splice_returning(
            vec![arr(vec![var("v"), var("setV")]), obj(vec![("v", var("v"))])],
            "__arr_9",
            read(),
        );
        assert_eq!(bound_to(&mixed, "set"), vec![untouched.clone()]);
        // A user-named receiver is not a destructuring temp.
        let named = splice_returning(
            vec![arr(vec![var("v"), var("setV")])],
            "pair",
            vec![let_("set", index("pair", 1))],
        );
        assert!(bound_to(&named, "pair.1").is_empty());
        assert_eq!(
            bound_to(&named, "set"),
            vec![format!("{:?}", index("pair", 1))]
        );
    }

    #[test]
    fn rename_respects_fnlit_param_shadowing() {
        // A callee local `p` is renamed, but a nested `(p) => p` closure's `p`
        // is the closure's own param and must stay untouched.
        let mut ren = HashMap::new();
        ren.insert("p".to_string(), "p#0".to_string());
        let mut inner_blocks = std::collections::BTreeMap::new();
        let (id, b) = one_block(0, vec![], Terminator::Return(Expr::Var("p".into()), None));
        inner_blocks.insert(id, b);
        let lambda = Expr::FnLit {
            id: ExprId(0),
            params: vec!["p".to_string()],
            body_cfg: Arc::new(CFG {
                entry: 0,
                blocks: inner_blocks,
                edges: vec![],
                constructs: true,
            }),
        };
        let renamed = rename_vars_expr(lambda, &ren);
        let Expr::FnLit { body_cfg, .. } = renamed else {
            panic!("expected FnLit");
        };
        let ret = &body_cfg.blocks[&0].term;
        assert!(
            matches!(ret, Terminator::Return(Expr::Var(v), _) if v == "p"),
            "shadowed closure param `p` must NOT be renamed: {ret:?}"
        );
    }
}
