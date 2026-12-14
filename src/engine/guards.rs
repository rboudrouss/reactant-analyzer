//! Does a write settle its own dominating guards? (ADR-042 §6)
//!
//! `if (user === null) setUser({…})` fires at most once: once the written
//! value sits in the slot, the guard is dead on every later run. The proof
//! walks the single-predecessor chain up from the call block collecting the
//! branch constraints it sits under, then tries three arguments on each:
//!
//! - **value** — rebind every var aliasing the slot to the written value and
//!   apply the engine's branch narrowing; if the guarded variable narrows to
//!   ⊥, the branch is dead in every later run;
//! - **relational** — the guard compares the slot against the very expression
//!   the write stores there, so the two sides are equal next render whatever
//!   they evaluate to (`write_settles_comparison`), and stay equal when that
//!   expression holds still across the loop (#209);
//! - **member** — the guard tests a member of the slot (`s.n`, or a name
//!   destructured from it), and the literal or allocation the write puts at
//!   that member contradicts it (`write_settles_member`, #244, #228), and so
//!   does what every in-place write into the slot's object stores there
//!   ([`MemberWrites`], #252).
//!
//! Two callers feed it different values — the churn graph the reference part
//! of an effect write, `setter-in-render` the whole value of a render write —
//! which is why it is a function over a row's facts and not a column.
//!
//! **Under every write of the slot** (#154). A guard that dies under its own
//! write can be revived by another write of the same slot on the next
//! automatic round — `setS(null)` beside `if (!s) setS({…})`. So the churn
//! graph asks the stronger question, [`converges_under_all_writes`]: the
//! site's guards die under its own write and under every other site's, each
//! taken with the facts that site ran under. Those facts are the conjuncts of
//! its guards that hold still across the loop ([`Invariance`]): the `else if
//! (!urlLeadId && sheet.leadId)` branch runs only while `urlLeadId` is falsy,
//! which is what keeps the `if (urlLeadId && …)` branch from firing again
//! after it. Two invariant conjuncts of opposite polarity on one spelling
//! contradict outright; the rest narrow the env the arms run from.
//!
//! **Under every write that runs whenever it runs** (#160). A site's guards
//! die under its own write and under every synchronous write of the same
//! body on the chain above it — `if (!req) return; setReq(false);
//! fetch().then(() => setSeeded(undefined))` schedules its continuation
//! only while `req` holds, and resets `req` on the same pass. A reviver
//! that itself fires at most once in the loop revives at most once, so the
//! churn graph excludes the sites it has already proven convergent: a least
//! fixpoint over the sites of a component, computed in `engine/churn.rs`.
//! (A greatest fixpoint would read two sites that revive each other as
//! convergent, which is exactly a loop.)

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::{
    domains::{
        AbstractDomain, Stability, StateValue,
        interp::{narrow_env_for_branch, narrowed_var},
        stores::AbstractEnv,
    },
    engine::purity::{self, Callee, Kind},
    ir::{
        ComponentId, QualifiedSlot,
        bindings::{local_bindings, must_slot_path, nested_bodies},
        cfg::{CFG, EdgeKind, Terminator},
        expr::{Expr, MarkerVal, Prim, SummaryValue, UnaryOp, mutation_receiver, object_member},
        free_vars::{call_free_key, collect_used_vars},
        hooks::HookEntry,
        module::{AccessKey, AccessorNames},
        stmt::{MemberKey, Stmt},
        types::{BlockId, HookLabel, Var},
    },
};

/// A slot and the fields a name reads off it: `(l, [])` is the slot itself,
/// `(l, ["n"])` its member `n` (#244).
pub type SlotPath = (HookLabel, Vec<String>);

/// The names the render binds on every path to a slot's read — `whole`, the
/// must-alias table (`engine::setters::must_state_vals`) — or to a member
/// path of one: `const { n } = s` binds `n` to `s.n` (#244). The same
/// certificate as `whole`'s ([`must_slot_path`]): no body of `scopes`
/// rebinds a name of the chain.
pub(crate) fn must_slot_paths(
    render_cfg: &CFG,
    scopes: &[(&[Var], &CFG)],
    whole: &HashMap<Var, HookLabel>,
) -> HashMap<Var, SlotPath> {
    let mut out: HashMap<Var, SlotPath> = whole
        .iter()
        .map(|(v, l)| (v.clone(), (*l, Vec::new())))
        .collect();
    for stmt in render_cfg.blocks.values().flat_map(|b| &b.stmts) {
        if let Stmt::Let { var, .. } = stmt
            && !out.contains_key(var)
            && let Some(path) = must_slot_path(&Expr::Var(var.clone()), render_cfg, scopes)
            && !path.1.is_empty()
        {
            out.insert(var.clone(), path);
        }
    }
    out
}

/// True when the dominating guards of `call_block` provably kill the call
/// once `written` sits in state slot `label` — the set fires at most once.
///
/// `exit_env` is the env the guards are narrowed from, and must be the env
/// of `cfg` itself (a render site); `eval` evaluates the literal the member
/// arm reads, and nothing else. `slots` is the must table
/// (`must_slot_paths`) and `members` the member writes of the slots'
/// objects, as for [`converges_under_all_writes`] (#231, #252). `held` says
/// whether a part of `written_expr` denotes one value on every pass of the
/// loop the caller judges (#331): `const x = n + 1; if (n !== x) setN(x)`
/// stores a value the next pass recomputes from the slot, so the guard
/// holds again. `assigned` is the component's [`assigned_names`].
#[allow(clippy::too_many_arguments)]
pub fn converges_once_written(
    cfg: &CFG,
    call_block: BlockId,
    slots: &HashMap<Var, SlotPath>,
    members: &MemberWrites<'_>,
    label: HookLabel,
    written: &StateValue,
    written_expr: Option<&Expr>,
    held: &dyn Fn(&Expr) -> bool,
    assigned: &HashSet<Var>,
    exit_env: &AbstractEnv<StateValue>,
    eval: &mut dyn FnMut(&Expr) -> StateValue,
) -> bool {
    let guards = site_guards(cfg, call_block);
    if guards.is_empty() {
        return false;
    }
    let own = Rewrite {
        label,
        value: written.clone(),
        expr: written_expr,
        scope: Some(cfg),
        held,
    };
    // `exit_env` is this body's own env: nothing is shadowed.
    let moves = Moves {
        assigned,
        bound: exit_env,
    };
    dead_once_written(&guards, None, slots, members, &[own], moves, exit_env, eval)
}

/// A write site of a slot, as the multi-site proof reads it (#154, #160).
pub struct WriteSite<'a> {
    /// The component whose body the write sits in.
    pub component: ComponentId,
    /// The body the write sits in.
    pub cfg: &'a CFG,
    /// The slot written, qualified by its owner.
    pub slot: QualifiedSlot,
    /// The block of `cfg` whose dominating guards the write runs under: its
    /// own for a synchronous write, the statement that scheduled it for a
    /// nested, deferred or repeating one — every guard on that chain held
    /// when the write was scheduled. `None` for a row with no position in
    /// `cfg`.
    pub guard_block: Option<BlockId>,
    /// Its block when it runs synchronously, once per pass — what makes it
    /// co-execute with the sites it dominates.
    pub block: Option<BlockId>,
    /// The write runs at most once per run of the statement that schedules
    /// it, or on a timer of its own — an interval's later ticks are external
    /// events, not rounds of the loop. False for a callback an unresolved
    /// callee may keep and call again (`WriterPhase::Unknown`): its guards
    /// say when it was handed out, not how often it runs.
    pub bounded: bool,
    /// Already proven to fire at most once in the automatic loop, so it
    /// revives nothing indefinitely (#160).
    pub convergent: bool,
    /// The value the write leaves in the slot.
    pub value: &'a StateValue,
    /// Argument 0 as written, when it is what the write leaves in the slot
    /// ([`Written::stored_expr`](crate::engine::Written::stored_expr)).
    pub expr: Option<&'a Expr>,
}

/// True when the write `peers[i]` fires at most once in the automatic loop:
/// its guards die under the writes that run whenever it runs — its own,
/// read as `own_value`, and every synchronous write of a local slot on the
/// chain above it — and under every other live write of those slots, each
/// taken with the invariant facts that site ran under.
///
/// `peers` are the sites of one component, the site under proof included;
/// a site of another component has guards in bodies this component's env
/// cannot read, so a slot named in `foreign` is never killed. `own_value`
/// is what the caller claims the site stores — the churn graph reads the
/// reference part of an effect write, since a `null` run stores no fresh
/// reference; the site fixpoint reads the whole value. `props_hold` is
/// handed to [`Invariance::holds`]: the caller says whether a loop can
/// reach the component through its props at all. `slots` names the render
/// names that read a slot, or a member path of one, on every path
/// (`must_slot_paths`): a name rebound to the written value must be the
/// slot, not a name tied to it on one arm. `members` are the member writes
/// of the slots' objects in any body of the component: a member a guard
/// tests holds what they store there as well as what a setter wrote (#252).
/// `assigned` is the component's [`assigned_names`].
#[allow(clippy::too_many_arguments)]
pub fn converges_under_all_writes(
    peers: &[WriteSite<'_>],
    i: usize,
    own_value: &StateValue,
    foreign: &HashSet<QualifiedSlot>,
    slots: &HashMap<Var, SlotPath>,
    members: &MemberWrites<'_>,
    invariance: &Invariance<'_>,
    props_hold: bool,
    assigned: &HashSet<Var>,
    exit_env: &AbstractEnv<StateValue>,
    eval: &mut dyn FnMut(&Expr) -> StateValue,
) -> bool {
    let moves = Moves {
        assigned,
        bound: exit_env,
    };
    let site = &peers[i];
    let Some(guard_block) = site.guard_block else {
        return false;
    };
    if !site.bounded || site.slot.0 != site.component {
        return false;
    }
    let chain = guard_chain(site.cfg, guard_block);
    let guards = site_guards(site.cfg, guard_block);
    if guards.is_empty() {
        return false;
    }
    // The kill set: this write, and every synchronous write of a local slot
    // in a block of the chain — those run on every pass this site runs on.
    // A slot written twice on the chain holds the join.
    let co: Vec<usize> = (0..peers.len())
        .filter(|&j| j != i)
        .filter(|&j| {
            let p = &peers[j];
            std::ptr::eq(p.cfg, site.cfg)
                && p.slot.0 == site.component
                && p.block.is_some_and(|b| chain.contains(&b))
        })
        .collect();
    let mine = let_bindings(site.cfg);
    let shadow = Shadow {
        lets: &mine,
        nested: nested_binders(site.cfg),
    };
    // Does a part of a written expression of this body denote one value on
    // every run (#209)?
    let held_here = |e: &Expr| invariance.holds(e, &mine, props_hold);
    let mut kill: Vec<Rewrite> = vec![Rewrite {
        label: site.slot.1,
        value: own_value.clone(),
        expr: site.expr,
        scope: Some(site.cfg),
        held: &held_here,
    }];
    for &j in &co {
        let p = &peers[j];
        match kill.iter_mut().find(|r| r.label == p.slot.1) {
            Some(r) => {
                r.value = r.value.join(p.value);
                r.expr = None;
            }
            None => kill.push(Rewrite {
                label: p.slot.1,
                value: p.value.clone(),
                expr: p.expr,
                scope: Some(site.cfg),
                held: &held_here,
            }),
        }
    }
    if !dead_once_written(
        &guards,
        Some(&shadow),
        slots,
        members,
        &kill,
        moves,
        exit_env,
        eval,
    ) {
        return false;
    }
    let held: Vec<(&Expr, bool)> = guards
        .iter()
        .copied()
        .filter(|(c, _)| invariance.holds(c, &mine, props_hold))
        .collect();
    // The other sites of a kill-set slot that may still fire: neither this
    // site, nor one of its co-executing writes, nor one already proven
    // convergent.
    let live = |label: HookLabel| -> Vec<&WriteSite<'_>> {
        (0..peers.len())
            .filter(|&j| j != i && !co.contains(&j))
            .map(|j| &peers[j])
            .filter(|p| p.slot == (site.component, label) && !p.convergent)
            .collect()
    };
    for k in &kill {
        if foreign.contains(&(site.component, k.label)) {
            return false;
        }
        for other in live(k.label) {
            let same = std::ptr::eq(other.cfg, site.cfg);
            let theirs = let_bindings(other.cfg);
            let facts: Vec<(&Expr, bool)> = other
                .guard_block
                .map(|b| site_guards(other.cfg, b))
                .unwrap_or_default()
                .into_iter()
                .filter(|(c, _)| invariance.holds(c, &theirs, props_hold))
                // Across bodies a name means the same thing only when neither
                // body binds it: both then read the closure.
                .filter(|(c, _)| same || names_unbound(c, &mine, &theirs))
                .collect();
            if contradicts(&held, &facts) {
                continue;
            }
            let mut env = exit_env.clone();
            for &(c, t) in &facts {
                env = narrow_env_for_branch(&env, c, t);
            }
            // After the other site's write the slot holds its value. Every
            // other slot of the kill set keeps its kill value when no live
            // site can have moved it — a convergent site moves it finitely
            // often, and each time this site's own run restores it — and
            // reads ⊤ otherwise.
            let mut rewrites: Vec<Rewrite> = kill
                .iter()
                .filter(|r| r.label != k.label && live(r.label).is_empty())
                .cloned()
                .collect();
            rewrites.push(Rewrite {
                label: k.label,
                value: other.value.clone(),
                expr: other.expr,
                // The relational arm reads it in this body only (`scope`).
                scope: same.then_some(site.cfg),
                held: &held_here,
            });
            if !dead_once_written(
                &guards,
                Some(&shadow),
                slots,
                members,
                &rewrites,
                moves,
                &env,
                eval,
            ) {
                return false;
            }
        }
    }
    true
}

/// Two invariant conjuncts on one spelling with opposite polarities. The
/// other site fired, so the spelling had its polarity in that run and, holding
/// still, in every run: this site's guard never holds beside it.
fn contradicts(held: &[(&Expr, bool)], facts: &[(&Expr, bool)]) -> bool {
    held.iter().any(|(c, t)| {
        let Some(k) = call_free_key(c) else {
            return false;
        };
        facts
            .iter()
            .any(|(f, u)| t != u && call_free_key(f).as_deref() == Some(k.as_str()))
    })
}

/// No name of `e` is bound in either body.
fn names_unbound(
    e: &Expr,
    a: &HashMap<&str, Option<&Expr>>,
    b: &HashMap<&str, Option<&Expr>>,
) -> bool {
    let mut used = HashSet::new();
    collect_used_vars(e, &mut used);
    used.iter()
        .all(|v| !a.contains_key(v.as_str()) && !b.contains_key(v.as_str()))
}

/// What holds still across the automatic runs of one loop (#154).
///
/// The loop re-renders on state writes alone, so what moves from one run to
/// the next is state, whatever is derived from it — a memo, a callback, a
/// hook's result — a fresh allocation, and whatever a body mutates.
/// Everything else holds: a literal; a name bound once, in the body or in the
/// render, to something that holds, and assigned by no function that does not
/// bind it; a name nothing binds — a prop, a module name — while props hold.
/// A call over held inputs holds when its callee is a function of them
/// ([`purity`]): `searchParams.get("leadId")` on a router's search params
/// does, `Math.random()` does not (#331). So does a memo or a callback whose
/// deps list is exact and holds: React hands back the cached value.
///
/// A hook whose summary says its result moves only on navigation — the
/// router's `useSearchParams`, `useParams`, `usePathname`, `useLocation` —
/// holds too, unless some body of the program the loop can run visibly
/// writes the store (#161, ADR-046): a URL changes through a navigation call
/// or a user event, and the loop can raise only the former. It holds only
/// while its hook's arguments do: the result moves with them. A member of an
/// object literal holds when the member does, which is how a value an
/// inlined custom hook hands back inside `{ searchParams }` keeps what the
/// hook knew.
pub struct Invariance<'a> {
    /// The render's bindings ([`let_bindings`]).
    pub render: &'a HashMap<&'a str, Option<&'a Expr>>,
    pub state_vals: &'a HashMap<Var, HookLabel>,
    pub memo_vals: &'a HashMap<Var, HookLabel>,
    /// The deps of each memo and callback whose list is exact.
    pub memo_deps: &'a HashMap<HookLabel, &'a [Expr]>,
    /// The names some body of the component writes or mutates.
    pub mutated: &'a HashSet<Var>,
    /// The names a function assigns without binding them
    /// ([`LoopFacts::assigned`]).
    pub assigned: &'a HashSet<Var>,
    /// Some body of the program the loop can run writes the store
    /// (`churn::build_edges`), so a held value may move inside the loop.
    pub store_moves: bool,
    /// The render arguments of each hook call a summary answers for, by the
    /// marker's label: what a held result moves with besides the store.
    pub hook_args: &'a HashMap<HookLabel, &'a [Expr]>,
    /// The documented kind of each library hook's result
    /// ([`purity::hook_result`]).
    pub hook_kinds: &'a HashMap<HookLabel, Kind>,
    /// The names the file binds at module level: never a global.
    pub module: &'a HashSet<Var>,
    /// The member names some accessor of the program defines (#334): a read
    /// of one this reader does not resolve to a member as written is a call
    /// it cannot see.
    pub accessors: &'a AccessorNames,
}

/// The per-component facts an [`Invariance`] reads, built once.
pub struct LoopFacts<'a> {
    /// The render's bindings ([`let_bindings`]).
    pub render_lets: Bindings<'a>,
    /// The names some render binding ties to a slot's read: a may reading,
    /// for what may move.
    pub state_vals: HashMap<Var, HookLabel>,
    /// The names the render binds to a memo's value on every path: a must
    /// reading, for what holds while the memo does (#444).
    pub memo_vals: HashMap<Var, HookLabel>,
    /// The deps of each memo and callback whose list is exact.
    pub memo_deps: HashMap<HookLabel, &'a [Expr]>,
    /// The render arguments of each hook call left to a summary.
    pub hook_args: HashMap<HookLabel, &'a [Expr]>,
    pub hook_kinds: HashMap<HookLabel, Kind>,
    /// The names some body writes or mutates: `written` (the module names
    /// some function of the program writes) and the receivers of every
    /// body's member writes and mutating calls.
    pub mutated: HashSet<Var>,
    /// The names a function of the component assigns without binding them
    /// itself: `let x = p; const f = () => { x = n + 1 }` leaves `x` bound
    /// once in the render, yet `f()` moves it (#331).
    pub assigned: HashSet<Var>,
    pub module: HashSet<Var>,
    /// What the program's accessors define (#334), as the component's heap
    /// knows it.
    pub accessors: &'a AccessorNames,
}

impl<'a> LoopFacts<'a> {
    pub fn of(comp: &'a crate::engine::AnalysisResult<StateValue>, written: &HashSet<Var>) -> Self {
        use crate::engine::setters::{
            must_alias_scopes, must_memo_vals, resolve_setter_aliases, state_val_labels,
        };
        let cfg = &comp.render_cfg;
        let bodies = || comp.hooks.iter().filter_map(HookEntry::body_cfg);
        let mut mutated = written.clone();
        mutated.extend(mutated_roots(cfg));
        for body in bodies() {
            mutated.extend(mutated_roots(body));
        }
        // A hook body's own writes are `written`'s (`render_deps::written_in`).
        let mut assigned = HashSet::new();
        for root in std::iter::once(cfg).chain(bodies()) {
            for (params, body) in nested_bodies(root) {
                assigned.extend(crate::engine::render_deps::written_roots(params, body));
            }
        }
        let custom = || {
            comp.hooks.iter().filter_map(|h| match h {
                HookEntry::Custom {
                    label,
                    args,
                    name,
                    import_source,
                    ..
                } => Some((*label, args.as_slice(), name, import_source)),
                _ => None,
            })
        };
        LoopFacts {
            render_lets: let_bindings(cfg),
            state_vals: resolve_setter_aliases(cfg, &state_val_labels(cfg)),
            memo_vals: must_memo_vals(cfg, &must_alias_scopes(cfg, &comp.hooks)),
            memo_deps: comp
                .hooks
                .iter()
                .filter_map(|h| match h {
                    HookEntry::Memo { label, deps, .. }
                    | HookEntry::Callback { label, deps, .. } => deps
                        .list()
                        .filter(|d| d.arity.exact().is_some())
                        .map(|d| (*label, d.as_slice())),
                    _ => None,
                })
                .collect(),
            hook_args: custom().map(|(l, args, ..)| (l, args)).collect(),
            hook_kinds: custom()
                .map(|(l, _, name, source)| (l, purity::hook_result(source.as_deref(), name)))
                .filter(|(_, k)| *k != Kind::Unknown)
                // `useRef`'s object, which React builds (#336).
                .chain(comp.hooks.iter().filter_map(|h| match h {
                    HookEntry::Ref { label, .. } => Some((*label, Kind::Plain)),
                    _ => None,
                }))
                .collect(),
            mutated,
            assigned,
            module: comp.module_consts.keys().cloned().collect(),
            accessors: comp.heap.defined(),
        }
    }

    /// The [`Invariance`] these facts answer, `store_moves` as its field.
    pub fn invariance(&self, store_moves: bool) -> Invariance<'_> {
        Invariance {
            render: &self.render_lets,
            state_vals: &self.state_vals,
            memo_vals: &self.memo_vals,
            memo_deps: &self.memo_deps,
            mutated: &self.mutated,
            assigned: &self.assigned,
            store_moves,
            hook_args: &self.hook_args,
            hook_kinds: &self.hook_kinds,
            module: &self.module,
            accessors: self.accessors,
        }
    }
}

impl<'a> Invariance<'a> {
    /// A name some body may move: it writes or mutates it, or a function
    /// assigns it without binding it.
    fn moves(&self, v: &str) -> bool {
        self.mutated.contains(v) || self.assigned.contains(v)
    }

    /// The kind of `e` read in `body`, as the purity model names it: a name
    /// through its one binding, a library hook's result by its documented
    /// kind, a member of an object literal by the member's, a free name of
    /// the language's global scope by its own.
    fn kind(&self, e: &Expr, body: Option<&Bindings<'_>>, depth: usize) -> Kind {
        if depth == 0 {
            return Kind::Unknown;
        }
        let next = depth - 1;
        match e.peel_ts() {
            Expr::Var(v) => {
                if self.moves(v)
                    || self.state_vals.contains_key(v)
                    || self.memo_vals.contains_key(v)
                {
                    return Kind::Unknown;
                }
                match self.binding(v, body) {
                    Some((Some(rhs), scope)) => self.kind(rhs, scope, next),
                    Some((None, _)) => Kind::Unknown,
                    None if self.module.contains(v) => Kind::Unknown,
                    None => purity::global(v),
                }
            }
            Expr::HookMarker(l, _) => self.hook_kinds.get(l).copied().unwrap_or_default(),
            Expr::FieldAccess { obj, field } => match self.member(obj, field, body) {
                Some(Member::Expr(m, scope)) => self.kind(m, scope, next),
                _ => Kind::Unknown,
            },
            other => purity::kind_of(
                other,
                &|v| self.kind(&Expr::Var(v.to_string()), body, next),
                self.accessors,
            ),
        }
    }

    /// A read of `key` this reader does not resolve to a member as written
    /// may run an accessor of the program (#334): a call it cannot see, of no
    /// known purity, whose result may be a new reference.
    fn unseen_call(&self, key: AccessKey<'_>, out: &mut Reads) {
        if self.accessors.may_run(key) {
            out.call = true;
            out.impure = true;
            out.reference = true;
        }
    }

    /// Does `e`, read in a body with `bindings`, denote the same value on
    /// every run? `props_hold` is false across an edge from another
    /// component's slot, whose change is what moves this component's props.
    pub fn holds(
        &self,
        e: &Expr,
        bindings: &HashMap<&str, Option<&Expr>>,
        props_hold: bool,
    ) -> bool {
        self.go(e, Some(bindings), props_hold, 8)
    }

    /// What `e`, read in `body` (whose names resolve before the render's),
    /// may depend on among the things a loop can move: the component's own
    /// slots, and whether it reads a prop (`holds`' reading of everything
    /// else, a call over held inputs included). `None` when it may depend on
    /// something else that moves — a memo, a mutated name, a hook result, a
    /// name bound in a nested closure or nowhere, an allocation.
    ///
    /// A name bound once reads what its right-hand side reads. A name bound
    /// more than once (a lowered `?:` or `&&` temp, a reassignment) also
    /// reads every branch condition of its body, which over-approximates the
    /// conditions that chose the binding: `x ? "a" : "b"` reads `x`. A state
    /// name is no exception: the alias table is a may reading, and a name
    /// bound to the read on one path only reads its other paths too (#222).
    ///
    /// A call is read as a function of its inputs: [`Reads::call`] says one
    /// was crossed, [`Reads::impure`] one whose callee is not known to be
    /// one ([`purity`], #224), and a global the builtin table knows reads
    /// nothing. Whether the value differs is the caller's question
    /// ([`call_may_differ`]).
    pub fn reads(
        &self,
        e: &Expr,
        body: &CFG,
        render: &CFG,
        free: &dyn Fn(&str) -> bool,
    ) -> Option<Reads> {
        let scopes = [ReadScope::of(body), ReadScope::of(render)];
        // The render reading its own names: a body already resolved there.
        let scopes: &[ReadScope] = if std::ptr::eq(body, render) {
            &scopes[1..]
        } else {
            &scopes
        };
        let mut out = Reads::default();
        let mut seen = HashSet::new();
        self.read_into(e, scopes, free, &mut out, &mut seen, 16)
            .then_some(out)
    }

    /// Does `e`, read in `body`, denote one value on every pass of a
    /// render-phase loop (#331)? Between two passes only the writes that may
    /// run in a render pass run, so `e` holds when it reads none of the slots
    /// they write (`moving`), no name a body moves, and crosses no call that
    /// may return another value on the same inputs: a pure builtin returning
    /// a primitive does not; any other call only when `value`, what `e`
    /// evaluates to, says it cannot ([`call_may_differ`]). A prop holds:
    /// React re-runs the component with the same props.
    pub fn holds_between_passes(
        &self,
        e: &Expr,
        body: &CFG,
        render: &CFG,
        free: &dyn Fn(&str) -> bool,
        moving: &HashSet<HookLabel>,
        value: &dyn Fn(&Expr) -> StateValue,
    ) -> bool {
        self.reads(e, body, render, free).is_some_and(|r| {
            r.slots.iter().all(|l| !moving.contains(l))
                && !((r.impure || r.reference) && call_may_differ(&value(e), |_| false, r.impure))
        })
    }

    /// `scopes` innermost first: a name resolves in the first scope that
    /// binds it, and its right-hand side reads from that scope outwards.
    fn read_into<'e>(
        &self,
        e: &'e Expr,
        scopes: &[ReadScope<'e>],
        free: &dyn Fn(&str) -> bool,
        out: &mut Reads,
        seen: &mut HashSet<&'e str>,
        depth: usize,
    ) -> bool
    where
        'a: 'e,
    {
        if depth == 0 {
            return false;
        }
        let next = depth - 1;
        let all = |es: &mut dyn Iterator<Item = &'e Expr>,
                   scopes: &[ReadScope<'e>],
                   out: &mut Reads,
                   seen: &mut HashSet<&'e str>| {
            for x in es {
                if !self.read_into(x, scopes, free, out, seen, next) {
                    return false;
                }
            }
            true
        };
        match e.peel_ts() {
            Expr::Lit(_) => true,
            Expr::StateVal(l) => {
                out.slots.insert(*l);
                true
            }
            Expr::Var(v) => {
                // A state name reads the slot through its binding
                // (`let s = StateVal(l)`), and every other binding with it.
                if self.memo_vals.contains_key(v)
                    || self.moves(v)
                    || scopes.iter().any(|s| s.nested.contains(v))
                {
                    return false;
                }
                let Some(at) = scopes
                    .iter()
                    .position(|s| s.bindings.contains_key(v.as_str()))
                else {
                    if free(v) {
                        out.props = true;
                        return true;
                    }
                    return false;
                };
                let scope = &scopes[at];
                // A name that reaches itself (`i = i + 1`) moves by itself.
                let Some((key, rhs)) = scope.bindings.get_key_value(v.as_str()) else {
                    return false;
                };
                if !seen.insert(key) {
                    return false;
                }
                let conds: &[&'e Expr] = if rhs.len() > 1 { &scope.conds } else { &[] };
                let ok = all(
                    &mut rhs.iter().copied().chain(conds.iter().copied()),
                    &scopes[at..],
                    out,
                    seen,
                );
                seen.remove(key);
                ok
            }
            // The kinds as written: a name's, which the scopes resolve, is
            // not known here.
            Expr::FieldAccess { obj, field } => {
                let kind = purity::kind_of(obj, &|_| Kind::Unknown, self.accessors);
                self.unseen_call(purity::access(kind, Some(field), Kind::Unknown), out);
                self.read_into(obj, scopes, free, out, seen, next)
            }
            Expr::IndexAccess { arr, idx } => {
                let constant = purity::constant_key(idx);
                let kind = |e: &Expr| purity::kind_of(e, &|_| Kind::Unknown, self.accessors);
                let key = purity::access(kind(arr), constant.as_deref(), kind(idx));
                self.unseen_call(key, out);
                all(
                    &mut [arr.as_ref(), idx.as_ref()].into_iter(),
                    scopes,
                    out,
                    seen,
                )
            }
            Expr::BinOp { lhs, rhs, .. } => all(
                &mut [lhs.as_ref(), rhs.as_ref()].into_iter(),
                scopes,
                out,
                seen,
            ),
            Expr::UnaryOp { arg, .. } => self.read_into(arg, scopes, free, out, seen, next),
            Expr::Call { fn_, args, .. } => {
                // A name's kind: a global nothing binds, or what its one
                // binding's right-hand side is, its own names left unknown.
                let unbound = |v: &str| {
                    !free(v)
                        && !self.moves(v)
                        && scopes
                            .iter()
                            .all(|s| !s.bindings.contains_key(v) && !s.nested.contains(v))
                };
                let shallow = |v: &str| {
                    if unbound(v) {
                        purity::global(v)
                    } else {
                        Kind::Unknown
                    }
                };
                let var = |v: &str| match scopes.iter().find_map(|s| s.bindings.get(v)) {
                    Some(rhs) if rhs.len() == 1 && !self.moves(v) => match rhs[0].peel_ts() {
                        Expr::HookMarker(l, _) => {
                            self.hook_kinds.get(l).copied().unwrap_or_default()
                        }
                        r => purity::kind_of(r, &shallow, self.accessors),
                    },
                    _ => shallow(v),
                };
                let callee = Callee::of(fn_, &mut |x| purity::kind_of(x, &var, self.accessors));
                let known = purity::call(
                    callee,
                    false,
                    args,
                    &|i| purity::kind_of(&args[i], &var, self.accessors),
                    &var,
                    self.accessors,
                );
                out.call = true;
                out.impure |= known.is_none();
                out.reference |= !matches!(known, Some(Kind::Str | Kind::Num | Kind::Bool));
                // A global holds: nothing of it to read.
                let global = matches!(
                    callee,
                    Callee::Value(Kind::Global(_)) | Callee::Method(Kind::Global(_), _)
                );
                // A known builtin's method is read off a receiver of its own
                // kind, never through an accessor of the program.
                let read = match fn_.peel_ts() {
                    Expr::FieldAccess { obj, .. } if known.is_some() => obj.as_ref(),
                    _ => fn_.as_ref(),
                };
                all(
                    &mut (!global).then_some(read).into_iter().chain(args.iter()),
                    scopes,
                    out,
                    seen,
                )
            }
            // A held value reads nothing the loop moves while the store holds
            // still, beyond what its hook's arguments read, in the render.
            Expr::HookMarker(l, MarkerVal::Summary(sv)) => {
                matches!(sv, SummaryValue::Held)
                    && !self.store_moves
                    && self.hook_args.get(l).is_some_and(|args| {
                        all(&mut args.iter(), &scopes[scopes.len() - 1..], out, seen)
                    })
            }
            Expr::SummaryVal(sv) => matches!(sv, SummaryValue::Held) && !self.store_moves,
            _ => false,
        }
    }

    /// Does the held summary `sv` of the hook call `label` hold? Only while
    /// the store does not move and its arguments, read in the render, hold.
    /// A summary value no call labels has no arguments to read.
    fn summary_holds(
        &self,
        sv: &SummaryValue,
        label: Option<HookLabel>,
        props_hold: bool,
        depth: usize,
    ) -> bool {
        matches!(sv, SummaryValue::Held)
            && !self.store_moves
            && label.is_none_or(|l| {
                self.hook_args
                    .get(&l)
                    .is_some_and(|args| args.iter().all(|a| self.go(a, None, props_hold, depth)))
            })
    }

    fn go(
        &self,
        e: &Expr,
        body: Option<&HashMap<&str, Option<&Expr>>>,
        props_hold: bool,
        depth: usize,
    ) -> bool {
        if depth == 0 {
            return false;
        }
        let next = depth - 1;
        match e.peel_ts() {
            Expr::Lit(_) => true,
            Expr::Var(v) => {
                if self.state_vals.contains_key(v) || self.moves(v) {
                    return false;
                }
                if let Some(&l) = self.memo_vals.get(v) {
                    return self.memo_holds(l, props_hold, next);
                }
                match self.binding(v, body) {
                    Some((Some(rhs), scope)) => self.go(rhs, scope, props_hold, next),
                    Some((None, _)) => false,
                    None => props_hold,
                }
            }
            Expr::MemoVal(l) | Expr::CallbackVal(l) => self.memo_holds(*l, props_hold, next),
            // A member read as written holds when the member does; any other
            // is computed from its object, unless an accessor of the program
            // may run there (#334).
            Expr::FieldAccess { obj, field } => match self.member(obj, field, body) {
                Some(Member::Expr(member, scope)) => self.go(member, scope, props_hold, next),
                Some(Member::Summary(sv, l)) => self.summary_holds(sv, Some(l), props_hold, next),
                None => {
                    let receiver = self.kind(obj, body, next);
                    let key = purity::access(receiver, Some(field), Kind::Unknown);
                    !purity::reads_accessor(self.accessors, receiver, key)
                        && self.go(obj, body, props_hold, next)
                }
            },
            Expr::IndexAccess { arr, idx } => {
                let member = match idx.peel_ts() {
                    Expr::Lit(Prim::Int(i)) => self.member(arr, &i.to_string(), body),
                    _ => None,
                };
                match member {
                    Some(Member::Expr(member, scope)) => self.go(member, scope, props_hold, next),
                    Some(Member::Summary(sv, l)) => {
                        self.summary_holds(sv, Some(l), props_hold, next)
                    }
                    None => {
                        let constant = purity::constant_key(idx);
                        let receiver = self.kind(arr, body, next);
                        let key = purity::access(
                            receiver,
                            constant.as_deref(),
                            self.kind(idx, body, next),
                        );
                        !purity::reads_accessor(self.accessors, receiver, key)
                            && self.go(arr, body, props_hold, next)
                            && self.go(idx, body, props_hold, next)
                    }
                }
            }
            Expr::BinOp { lhs, rhs, .. } => {
                self.go(lhs, body, props_hold, next) && self.go(rhs, body, props_hold, next)
            }
            Expr::UnaryOp { arg, .. } => self.go(arg, body, props_hold, next),
            Expr::Call { fn_, args, .. } => {
                // Only a callee that is a function of its inputs: a global
                // has nothing of its own to read.
                let kind = |x: &Expr| self.kind(x, body, next);
                let callee = Callee::of(fn_, &mut |x| kind(x));
                let pure = purity::call(
                    callee,
                    false,
                    args,
                    &|i| kind(&args[i]),
                    &|v| kind(&Expr::Var(v.to_string())),
                    self.accessors,
                )
                .is_some();
                let global = matches!(
                    callee,
                    Callee::Value(Kind::Global(_)) | Callee::Method(Kind::Global(_), _)
                );
                // A known builtin's method is read off a receiver of its own
                // kind, never through an accessor of the program.
                let read = match fn_.peel_ts() {
                    Expr::FieldAccess { obj, .. } => obj.as_ref(),
                    other => other,
                };
                pure && (global || self.go(read, body, props_hold, next))
                    && args.iter().all(|a| self.go(a, body, props_hold, next))
            }
            Expr::HookMarker(l, MarkerVal::Summary(sv)) => {
                self.summary_holds(sv, Some(*l), props_hold, next)
            }
            Expr::SummaryVal(sv) => self.summary_holds(sv, None, props_hold, next),
            // State, memos, callbacks, other hooks, allocations, elements.
            _ => false,
        }
    }

    /// Does memo or callback `label` hand back its cached value on every run?
    /// Its deps are read in the render.
    fn memo_holds(&self, label: HookLabel, props_hold: bool, depth: usize) -> bool {
        self.memo_deps
            .get(&label)
            .is_some_and(|deps| deps.iter().all(|d| self.go(d, None, props_hold, depth)))
    }

    /// What `v` is bound to, and the scope its right-hand side reads in: the
    /// body's binding when the body has one, else the render's, whose
    /// right-hand side reads render names. `None` when nothing binds it.
    fn binding<'e>(
        &'e self,
        v: &str,
        body: Option<&'e Bindings<'e>>,
    ) -> Option<(Option<&'e Expr>, Option<&'e Bindings<'e>>)> {
        if let Some(b) = body
            && let Some(bound) = b.get(v)
        {
            return Some((*bound, body));
        }
        self.render.get(v).map(|bound| (*bound, None))
    }

    /// The member `field` of what the name `obj` is bound to: an object
    /// literal's member, with the scope the literal was bound in, or the
    /// summary of a shaped hook result's member (a destructured
    /// `useSearchParams()` tuple). `None` for a name that moves — state, a
    /// memo, a mutated object — whatever it is bound to.
    fn member<'e>(
        &'e self,
        obj: &'e Expr,
        field: &str,
        body: Option<&'e Bindings<'e>>,
    ) -> Option<Member<'e>> {
        let Expr::Var(v) = obj.peel_ts() else {
            return None;
        };
        if self.state_vals.contains_key(v) || self.memo_vals.contains_key(v) || self.moves(v) {
            return None;
        }
        let (Some(rhs), scope) = self.binding(v, body)? else {
            return None;
        };
        match rhs.peel_ts() {
            Expr::ObjectLit { fields, .. } => {
                object_member(fields, field).map(|m| Member::Expr(m, scope))
            }
            Expr::HookMarker(l, MarkerVal::Summary(SummaryValue::Shape { members, .. })) => members
                .iter()
                .find(|(k, _)| k == field)
                .map(|(_, sv)| Member::Summary(sv, *l)),
            _ => None,
        }
    }
}

/// What [`Invariance::member`] resolves a member read to.
enum Member<'e> {
    Expr(&'e Expr, Option<&'e Bindings<'e>>),
    /// A shaped hook result's member, with the label of the hook call.
    Summary(&'e SummaryValue, HookLabel),
}

/// The names a body binds ([`let_bindings`]).
pub type Bindings<'e> = HashMap<&'e str, Option<&'e Expr>>;

/// What a value may depend on among the things a loop moves
/// ([`Invariance::reads`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reads {
    /// The component's own slots it reads.
    pub slots: BTreeSet<HookLabel>,
    /// It reads a prop, which moves with another component's slots.
    pub props: bool,
    /// It passes through a call, whose result may be a new reference
    /// ([`call_may_differ`], #218).
    pub call: bool,
    /// One of those calls is not known to compute the same content from the
    /// same inputs ([`purity`], #224).
    pub impure: bool,
    /// One of those calls is not known to return a primitive: its result may
    /// be a reference, new at each call.
    pub reference: bool,
}

/// May a value that passed through a call differ between two runs over the
/// same inputs? In content, when a callee is not known to be a function of
/// its inputs (`impure`: `Math.random()`, an import): only the value can say
/// no, one value at every run. In identity, when it may be a reference the
/// call allocated: not when it holds no reference or a stable one. Either
/// way a reference versioned only by slots `covered` says the caller
/// already follows holds (#218, #224).
pub fn call_may_differ(
    v: &StateValue,
    covered: impl Fn(QualifiedSlot) -> bool,
    impure: bool,
) -> bool {
    let followed = matches!(&v.reference, Stability::Versioned(s) if s.iter().all(|&q| covered(q)));
    if impure {
        !(v.is_single_value() || (v.is_reference_only() && followed))
    } else {
        v.other || !(followed || matches!(v.reference, Stability::Bottom | Stability::Stable))
    }
}

/// One scope [`Invariance::reads`] resolves names in.
struct ReadScope<'e> {
    /// Every right-hand side of each name bound at this level.
    bindings: HashMap<&'e str, Vec<&'e Expr>>,
    /// Every branch condition at this level.
    conds: Vec<&'e Expr>,
    /// Every name a function nested in this body binds: it may shadow a name
    /// of this scope at the read, so it is never resolved here.
    nested: HashSet<Var>,
}

impl<'e> ReadScope<'e> {
    fn of(cfg: &'e CFG) -> Self {
        let conds = cfg
            .blocks
            .values()
            .filter_map(|b| match &b.term {
                Terminator::Branch { cond, .. } => Some(cond),
                _ => None,
            })
            .collect();
        ReadScope {
            bindings: local_bindings(cfg),
            conds,
            nested: nested_binders(cfg),
        }
    }
}

/// Every name a function nested in `cfg` binds, its parameters included.
fn nested_binders(cfg: &CFG) -> HashSet<Var> {
    fn closures(e: &Expr, out: &mut HashSet<Var>) {
        if let Expr::FnLit {
            params, body_cfg, ..
        } = e
        {
            out.extend(params.iter().cloned());
            crate::engine::setters::collect_binders(body_cfg, out);
            return;
        }
        e.for_each_child(&mut |c| closures(c, out));
    }
    let mut nested = HashSet::new();
    cfg.for_each_expr(&mut |e| closures(e, &mut nested));
    nested
}

/// What tells [`dead_once_written`] a name may hold another value at one
/// guard than at another: `assigned`, the component's [`assigned_names`],
/// and `bound`, the env of the body the guards are read from, which binds
/// every name the component binds there.
#[derive(Clone, Copy)]
struct Moves<'a> {
    assigned: &'a HashSet<Var>,
    bound: &'a AbstractEnv<StateValue>,
}

/// The names some body of a component may give a second value: the names
/// an assignment targets in its render, in a hook body or in a function
/// nested in either, and the names one body binds with more than one
/// `let`. The settling proofs carry no guard's fact on them from one
/// guard to the next ([`converges_under_all_writes`]).
pub fn assigned_names(render: &CFG, hooks: &[HookEntry]) -> HashSet<Var> {
    fn body(cfg: &CFG, out: &mut HashSet<Var>) {
        let mut lets: HashSet<&Var> = HashSet::new();
        for stmt in cfg.blocks.values().flat_map(|b| &b.stmts) {
            match stmt {
                Stmt::Assign { var, .. } => {
                    out.insert(var.clone());
                }
                Stmt::Let { var, .. } if !lets.insert(var) => {
                    out.insert(var.clone());
                }
                _ => {}
            }
        }
        cfg.for_each_expr(&mut |e| nested(e, out));
    }
    fn nested(e: &Expr, out: &mut HashSet<Var>) {
        if let Expr::FnLit { body_cfg, .. } = e {
            body(body_cfg, out);
            return;
        }
        e.for_each_child(&mut |c| nested(c, out));
    }
    let mut out = HashSet::new();
    body(render, &mut out);
    for cfg in hooks.iter().filter_map(HookEntry::body_cfg) {
        body(cfg, &mut out);
    }
    out
}

/// The names a body binds: `Some(rhs)` for a name bound by exactly one `let`
/// and never assigned, `None` for one bound any other way — its value at a
/// site depends on where the site is.
pub fn let_bindings(cfg: &CFG) -> Bindings<'_> {
    let mut map: HashMap<&str, Option<&Expr>> = HashMap::new();
    for block in cfg.blocks.values() {
        for stmt in &block.stmts {
            match stmt {
                Stmt::Let { var, rhs, .. } => {
                    map.entry(var.as_str())
                        .and_modify(|b| *b = None)
                        .or_insert(Some(rhs));
                }
                Stmt::Assign { var, .. } => {
                    map.insert(var.as_str(), None);
                }
                _ => {}
            }
        }
    }
    map
}

/// The names a body mutates: the receivers of its member writes and of its
/// mutating calls (the ADR-028 list), nested closures included.
pub(crate) fn mutated_roots(body: &CFG) -> HashSet<Var> {
    fn exprs(e: &Expr, out: &mut HashSet<Var>) {
        if let Some(r) = mutation_receiver(e).and_then(Expr::root_var) {
            out.insert(r.clone());
        }
        if let Expr::FnLit { body_cfg, .. } = e {
            out.extend(mutated_roots(body_cfg));
            return;
        }
        e.for_each_child(&mut |c| exprs(c, out));
    }
    let mut out = HashSet::new();
    for stmt in body.blocks.values().flat_map(|b| &b.stmts) {
        if let Stmt::MemberWrite { obj, .. } = stmt
            && let Some(r) = obj.root_var()
        {
            out.insert(r.clone());
        }
    }
    body.for_each_expr(&mut |e| exprs(e, &mut out));
    out
}

/// One in-place write into the object a slot holds (#252): the member path
/// below the slot it writes, `None` for a segment no name settles (a computed
/// key), and what it stores there — the right-hand side of a member
/// assignment, `None` for a mutating call, which may change any member of
/// its receiver.
struct MemberWrite<'a> {
    path: Vec<Option<String>>,
    value: Option<&'a Expr>,
}

/// A slot an expression may read the object of, and the member path below
/// the slot it reads.
type Root = (HookLabel, Vec<Option<String>>);

/// The member writes of every slot's object in one component, in any of its
/// bodies, handlers and closures included (#252): what a guard on a member
/// of the slot may read besides what a setter wrote there.
///
/// A receiver roots at a slot when it reads the slot through names, members
/// and indices: a binding of its name in any body, a functional updater's
/// or a reducer's state parameter. Names are not scoped — a spelling is
/// every binding of it in the component, a may reading. A receiver whose
/// chase meets a name bound through itself (`n = n.next`), or runs past the
/// alias depth, may sit at any depth of every slot the name's bindings reach
/// at all, and leaves each member of those slots unknown (`deep`, #275);
/// a slot no binding of it reaches keeps its members.
#[derive(Default)]
pub struct MemberWrites<'a> {
    by_slot: HashMap<HookLabel, Vec<MemberWrite<'a>>>,
    deep: HashSet<HookLabel>,
}

impl<'a> MemberWrites<'a> {
    pub(crate) fn of(comp: &'a crate::engine::AnalysisResult<StateValue>) -> Self {
        /// The function literals `e` holds, outside one another.
        fn fns<'a>(e: &'a Expr, out: &mut Vec<&'a Expr>) {
            match e {
                Expr::FnLit { .. } => out.push(e),
                _ => e.for_each_child(&mut |c| fns(c, out)),
            }
        }
        let setters = crate::engine::setters::all_setter_labels(comp);
        // The state parameter of a reducer or a functional updater: the
        // slot's object, handed in by React.
        let mut held: HashMap<&'a str, Vec<HookLabel>> = HashMap::new();
        let mut hold = |f: &'a Expr, slots: &mut dyn Iterator<Item = HookLabel>| {
            if let Expr::FnLit { params, .. } = f
                && let Some(p) = params.first()
            {
                held.entry(p.as_str()).or_default().extend(slots);
            }
        };
        let mut lits: Vec<&'a Expr> = Vec::new();
        let mut bodies: Vec<&'a CFG> = vec![&comp.render_cfg];
        for hook in &comp.hooks {
            match hook {
                HookEntry::State {
                    label,
                    reducer: Some(r),
                    ..
                } => {
                    hold(r.peel_ts(), &mut std::iter::once(*label));
                    fns(r, &mut lits);
                }
                HookEntry::Custom { args, .. } => args.iter().for_each(|a| fns(a, &mut lits)),
                _ => bodies.extend(hook.body_cfg()),
            }
        }
        bodies.extend(lits.iter().filter_map(|f| match f {
            Expr::FnLit { body_cfg, .. } => Some(&**body_cfg),
            _ => None,
        }));
        for i in 0..bodies.len() {
            bodies.extend(nested_bodies(bodies[i]).into_iter().map(|(_, b)| b));
        }
        let mut lets: HashMap<&'a str, Vec<&'a Expr>> = HashMap::new();
        // Each receiver, with the write into it below the receiver: a
        // mutating call writes any member, with a value nothing says.
        let mut writes: Vec<(&'a Expr, MemberWrite<'a>)> = Vec::new();
        fn calls<'a>(e: &'a Expr, f: &mut impl FnMut(&'a Expr)) {
            if matches!(e, Expr::FnLit { .. }) {
                return; // a body of its own, walked as one
            }
            f(e);
            e.for_each_child(&mut |c| calls(c, f));
        }
        for body in &bodies {
            for stmt in body.blocks.values().flat_map(|b| &b.stmts) {
                match stmt {
                    Stmt::Let { var, rhs, .. } | Stmt::Assign { var, rhs, .. } => {
                        lets.entry(var.as_str()).or_default().push(rhs);
                    }
                    Stmt::MemberWrite { obj, key, rhs, .. } => {
                        let (path, value) = (vec![member_key(key)], Some(rhs));
                        writes.push((obj, MemberWrite { path, value }));
                    }
                    Stmt::ExprStmt(..) => {}
                }
            }
            body.for_each_expr(&mut |e| {
                calls(e, &mut |e| {
                    if let Some(recv) = mutation_receiver(e) {
                        let path = vec![None];
                        writes.push((recv, MemberWrite { path, value: None }));
                    }
                    if let Expr::Call { fn_, args, .. } = e
                        && let Expr::Var(f) = fn_.peel_ts()
                        && let Some(updater) = args.first()
                    {
                        hold(updater.peel_ts(), &mut setters.targets(f));
                    }
                });
            });
        }
        let mut out = MemberWrites::default();
        for (recv, write) in writes {
            for (label, mut path) in out.roots(recv, &lets, &held, &mut Vec::new()) {
                path.extend(write.path.iter().cloned());
                let value = write.value;
                out.by_slot
                    .entry(label)
                    .or_default()
                    .push(MemberWrite { path, value });
            }
        }
        out
    }

    /// The slots `e` may read the object of, each with the member path below
    /// the slot.
    fn roots(
        &mut self,
        e: &'a Expr,
        lets: &HashMap<&'a str, Vec<&'a Expr>>,
        held: &HashMap<&'a str, Vec<HookLabel>>,
        stack: &mut Vec<&'a str>,
    ) -> Vec<Root> {
        let below = |mut roots: Vec<Root>, seg: Option<String>| {
            for (_, path) in &mut roots {
                path.push(seg.clone());
            }
            roots
        };
        match e.peel_ts() {
            Expr::StateVal(l) => vec![(*l, Vec::new())],
            Expr::FieldAccess { obj, field } => {
                below(self.roots(obj, lets, held, stack), Some(field.clone()))
            }
            Expr::IndexAccess { arr, idx } => {
                below(self.roots(arr, lets, held, stack), index_name(idx))
            }
            Expr::Var(v) => {
                if stack.contains(&v.as_str()) || stack.len() >= crate::ir::bindings::MAX_ALIAS_HOPS
                {
                    reach(e, lets, held, &mut HashSet::new(), &mut self.deep);
                    return Vec::new();
                }
                let mut out: Vec<_> = held
                    .get(v.as_str())
                    .into_iter()
                    .flatten()
                    .map(|l| (*l, Vec::new()))
                    .collect();
                stack.push(v.as_str());
                for rhs in lets.get(v.as_str()).into_iter().flatten() {
                    out.extend(self.roots(rhs, lets, held, stack));
                }
                stack.pop();
                out
            }
            _ => Vec::new(),
        }
    }

    /// What the member at `segs` of slot `label`'s object may hold besides
    /// what a setter put there: the expression each member write stores at
    /// it — read off the literal a write to a shorter path stores — or
    /// `None` when some write stores there what no expression says.
    fn at(&self, label: HookLabel, segs: &[String]) -> Option<Vec<&'a Expr>> {
        if self.deep.contains(&label) {
            return None;
        }
        let mut out = Vec::new();
        for w in self.by_slot.get(&label).into_iter().flatten() {
            let reaches = w.path.len() <= segs.len()
                && w.path
                    .iter()
                    .zip(segs)
                    .all(|(p, s)| p.as_ref().is_none_or(|p| p == s));
            if reaches {
                out.push(written_at(w.value?, &segs[w.path.len()..])?);
            }
        }
        Some(out)
    }
}

/// Every slot `e` may read the object of, through the edges
/// [`MemberWrites::roots`] follows, with no depth: the slots a receiver the
/// chase cut short may sit at (#275). `seen` ends a name bound through itself.
fn reach<'a>(
    e: &'a Expr,
    lets: &HashMap<&'a str, Vec<&'a Expr>>,
    held: &HashMap<&'a str, Vec<HookLabel>>,
    seen: &mut HashSet<&'a str>,
    out: &mut HashSet<HookLabel>,
) {
    match e.peel_ts() {
        Expr::StateVal(l) => {
            out.insert(*l);
        }
        Expr::FieldAccess { obj, .. } => reach(obj, lets, held, seen, out),
        Expr::IndexAccess { arr, .. } => reach(arr, lets, held, seen, out),
        Expr::Var(v) => {
            if !seen.insert(v.as_str()) {
                return;
            }
            out.extend(held.get(v.as_str()).into_iter().flatten().copied());
            for rhs in lets.get(v.as_str()).into_iter().flatten() {
                reach(rhs, lets, held, seen, out);
            }
        }
        _ => {}
    }
}

/// The member a key names, when a constant names it.
fn member_key(key: &MemberKey) -> Option<String> {
    match key {
        MemberKey::Field(f) => Some(f.clone()),
        MemberKey::Index(i) => index_name(i),
    }
}

/// The member an index names, when it is a constant.
fn index_name(idx: &Expr) -> Option<String> {
    match idx.peel_ts() {
        Expr::Lit(Prim::String(s)) => Some(s.clone()),
        Expr::Lit(Prim::Int(n)) => Some(n.to_string()),
        _ => None,
    }
}

/// The blocks that run on every pass `call_block` runs on: itself and the
/// single-predecessor chain above it, up to a join point or the entry.
pub fn guard_chain(cfg: &CFG, call_block: BlockId) -> Vec<BlockId> {
    let mut chain = vec![call_block];
    let mut cur = call_block;
    while cur != cfg.entry {
        let mut preds = cfg.edges.iter().filter(|e| e.to == cur);
        let (Some(edge), None) = (preds.next(), preds.next()) else {
            break; // join point or entry: stop collecting dominators
        };
        cur = edge.from;
        chain.push(cur);
    }
    chain
}

/// The conjunctive facts a site runs under: the branch constraints on the
/// single-predecessor chain above `call_block`, expanded through the lowered
/// short-circuit temps. Empty for an unguarded site.
pub fn site_guards(cfg: &CFG, call_block: BlockId) -> Vec<(&Expr, bool)> {
    let mut guards: Vec<(&Expr, bool)> = Vec::new();
    for pair in guard_chain(cfg, call_block).windows(2) {
        let (to, from) = (pair[0], pair[1]);
        if let Some(edge) = cfg.edges.iter().find(|e| e.from == from && e.to == to)
            && let Some(pb) = cfg.blocks.get(&from)
            && let Terminator::Branch { cond, .. } = &pb.term
        {
            match edge.kind {
                EdgeKind::IfTrue => guards.push((cond, true)),
                EdgeKind::IfFalse => guards.push((cond, false)),
                _ => {}
            }
        }
    }

    // Compound booleans (`a || b`, `a && b`) lower to a short-circuit temp
    // (`__tN`) branched on directly — narrowing `__tN` alone proves nothing
    // about the slot read inside an operand. Expand each guard into the
    // conjunctive facts it implies over the operands.
    let mut conjuncts: Vec<(&Expr, bool)> = Vec::new();
    for (cond, taken) in guards {
        expand_guard(cfg, cond, taken, 4, &mut conjuncts);
    }
    conjuncts
}

/// What a write leaves in a slot, as the arms read it.
#[derive(Clone)]
struct Rewrite<'a> {
    label: HookLabel,
    value: StateValue,
    /// Argument 0 as written; the member arm reads a literal off it.
    expr: Option<&'a Expr>,
    /// The body the relational arm may read `expr`'s names against — `None`
    /// when the write sits in another body, whose names mean something else
    /// at the guard.
    scope: Option<&'a CFG>,
    /// Does a part of `expr` denote the same value on every run of the loop?
    /// The relational arm's "both sides are one value next render" is a fact
    /// about the render after the write only: a written `t` another write
    /// moves makes `s !== t` true again (#209).
    held: &'a dyn Fn(&Expr) -> bool,
}

/// The body a site's guards sit in, when the env they are narrowed from is
/// not that body's own.
struct Shadow<'a> {
    /// What the body binds ([`let_bindings`]).
    lets: &'a Bindings<'a>,
    /// What a function nested in it binds ([`nested_binders`]): such a
    /// closure may reassign a body name between its binding and the guard.
    nested: HashSet<Var>,
}

/// What a guard's names read: the render's must table, under the bindings of
/// the site's body.
struct Names<'a> {
    slots: &'a HashMap<Var, SlotPath>,
    body: Option<&'a Shadow<'a>>,
}

impl Names<'_> {
    /// The slot and member path `e` reads on every path at the guard: a name
    /// the site's body binds once, never in a closure, reads what its
    /// right-hand side reads (`const { n } = s`, #244); any other name the
    /// body binds reads nothing certain; a name it does not bind is the
    /// render's.
    fn path(&self, e: &Expr) -> Option<SlotPath> {
        self.go(e, crate::ir::bindings::MAX_ALIAS_HOPS)
    }

    fn go(&self, e: &Expr, depth: usize) -> Option<SlotPath> {
        if depth == 0 {
            return None;
        }
        match e.peel_ts() {
            Expr::Var(v) => match self
                .body
                .and_then(|b| b.lets.get(v.as_str()).map(|r| (b, r)))
            {
                Some((b, Some(rhs))) if !b.nested.contains(v) => self.go(rhs, depth - 1),
                Some(_) => None,
                None => self.slots.get(v).cloned(),
            },
            Expr::FieldAccess { obj, field } => {
                let (l, mut path) = self.go(obj, depth - 1)?;
                path.push(field.clone());
                Some((l, path))
            }
            _ => None,
        }
    }
}

/// True when `guards`, the conjuncts of one site, are all dead once every
/// `rewrite` sits in its slot, starting from `env`.
///
/// `shadowed` is the site's body when `env` is not that body's env — the
/// render exit env under an effect body. The names it binds read ⊤: the
/// render may bind the same name to something else (a lowered short-circuit
/// temp `__t0` most of all), and narrowing that value would pronounce a
/// guard dead on a name it does not test (#162).
///
/// The guards sit at different points of the run, so what one proves of a
/// name holds at another only while nothing assigns the name between them.
/// A name some body of the component assigns (`assigned`), or that the
/// component does not bind, which code it calls may assign, is read from ⊤
/// at each guard that narrows it: no fact on it passes from one guard to
/// the next, and its value at the end of the body says nothing of it there.
#[allow(clippy::too_many_arguments)]
fn dead_once_written(
    guards: &[(&Expr, bool)],
    shadowed: Option<&Shadow<'_>>,
    slots: &HashMap<Var, SlotPath>,
    members: &MemberWrites<'_>,
    rewrites: &[Rewrite<'_>],
    moves: Moves<'_>,
    env: &AbstractEnv<StateValue>,
    eval: &mut dyn FnMut(&Expr) -> StateValue,
) -> bool {
    let moved = |x: &str| {
        !slots.contains_key(x)
            && (moves.assigned.contains(x)
                || !(moves.bound.contains(x) || shadowed.is_some_and(|s| s.lets.contains_key(x))))
    };
    let mut env = env.clone();
    for name in shadowed.into_iter().flat_map(|s| s.lets.keys()) {
        env.extend((*name).to_string(), StateValue::top());
    }
    let names = Names {
        slots,
        body: shadowed,
    };
    // The render names that read the whole slot at the guard: a name the
    // site's body binds is that binding, not the render's read.
    let slots_of = |label: HookLabel| -> Vec<&Var> {
        slots
            .iter()
            .filter(|(v, (l, path))| {
                *l == label
                    && path.is_empty()
                    && !shadowed.is_some_and(|s| s.lets.contains_key(v.as_str()))
            })
            .map(|(v, _)| v)
            .collect()
    };
    for rewrite in rewrites {
        for v in slots_of(rewrite.label) {
            env.extend(v.clone(), rewrite.value.clone());
        }
    }

    for &(cond, taken) in guards {
        for rewrite in rewrites {
            // The member path `e` reads off this rewrite's slot.
            let path = |e: &Expr| {
                names
                    .path(e)
                    .filter(|(l, _)| *l == rewrite.label)
                    .map(|(_, path)| path)
            };
            // What else lands at a member of the slot: the member writes
            // into its object, wherever they sit (#252).
            let others = |segs: &[String]| members.at(rewrite.label, segs);
            // Relational arm: the guard compares the slot against an
            // expression the write puts *into* the slot, so the two sides
            // are the same value on the next render whatever that value is
            // — and on every later one only while that expression holds,
            // and no member write moves the path it reads. An interval
            // domain cannot say that — `x < y` after `x := y` needs the two
            // to be related, not bounded — but the spellings can.
            let unmoved =
                |e: &Expr| path(e).filter(|segs| others(segs).is_some_and(|o| o.is_empty()));
            if let (Some(arg), Some(scope)) = (rewrite.expr, rewrite.scope)
                && write_settles_comparison(cond, taken, &unmoved, arg, scope, rewrite.held, eval)
            {
                return true;
            }
            // Member arm: the guard tests a *member* of the slot, so the
            // value written at that member answers it — the whole-slot
            // lookup below cannot, since the slot is one abstract value
            // (#90, #244) — joined with what the member writes store there.
            if let Some(arg) = rewrite.expr
                && write_settles_member(cond, taken, &path, arg, &others, eval)
            {
                return true;
            }
        }
        if let Some(x) = narrowed_var(cond)
            && moved(x)
        {
            env.extend(x.to_string(), StateValue::top());
        }
        let narrowed = narrow_env_for_branch(&env, cond, taken);
        if let Some(x) = narrowed_var(cond)
            && narrowed.lookup(x).is_bottom_value()
        {
            return true;
        }
        env = narrowed;
    }
    false
}

/// Does the write make `cond` a constant that contradicts `taken`?
///
/// True when one side of the comparison is a path rooted at the written slot
/// and the other is, verbatim, the expression the write stores at that path:
/// `if (scale < scaleForCurrentValue) setScale(scaleForCurrentValue)`, and
/// through an object literal, `if (s.leadId !== urlLeadId) setS({ leadId:
/// urlLeadId, … })`. Both sides then denote the same value on the next render,
/// so `<`, `>`, `!=` and `!==` are false and `==`, `===`, `<=`, `>=` are true.
///
/// Verbatim is checked with [`call_free_key`]: a call may not return the same
/// thing twice, so a claim that two spellings are one value cannot cross one.
/// And the stored expression must hold still (`held`): the guard is dead on
/// every later render only while the slot and it stay one value (#209).
fn write_settles_comparison(
    cond: &Expr,
    taken: bool,
    slot_path: &dyn Fn(&Expr) -> Option<Vec<String>>,
    written_expr: &Expr,
    cfg: &CFG,
    held: &dyn Fn(&Expr) -> bool,
    eval: &mut dyn FnMut(&Expr) -> StateValue,
) -> bool {
    use crate::ir::expr::BinOp::*;
    let Expr::BinOp { op, lhs, rhs } = cond.peel_ts() else {
        return false;
    };
    // Both sides denote the same value next render, so equality and the
    // non-strict orders hold and the strict ones do not. `NaN` is the one
    // value that breaks that, and it cannot bite: React bails out of a state
    // update whose value is `Object.is`-equal to the current one, so a slot
    // holding `NaN` re-written with `NaN` neither re-renders nor re-runs.
    let settled = match op {
        Eq | LooseEq | Leq | Geq => true,
        Neq | LooseNeq | Lt | Gt => false,
        _ => return false,
    };
    if settled == taken {
        return false; // the guard survives its own write; nothing proved
    }
    [(lhs, rhs), (rhs, lhs)].iter().any(|(side, other)| {
        let Some(segs) = slot_path(side) else {
            return false;
        };
        let Some(at) = written_at(written_expr, &segs) else {
            return false;
        };
        // A spelling of an allocation denotes a new reference on every run:
        // `const x = {}; if (s !== x) setS(x)` holds again after every write
        // (#156). The claim below is about two spellings being one value
        // across runs, so neither side may be one.
        if fresh_spelling(at, cfg, eval) || fresh_spelling(other, cfg, eval) || !held(at) {
            return false;
        }
        let keys = value_keys(at, cfg);
        !keys.is_empty() && value_keys(other, cfg).iter().any(|k| keys.contains(k))
    })
}

/// Is `e` a spelling of a fresh allocation? Syntactically: an object, array,
/// function or element literal, a `new`, a name the body binds to one on any
/// of its right-hand sides, or an operator that may return one (`a || {}`);
/// fails closed past the alias depth. Semantically: a spelling the converged
/// env evaluates to a reference that may be per-render — a render-level
/// `const empty = {}` the body's bindings do not see, or `x ?? {}` (#304).
fn fresh_spelling(e: &Expr, cfg: &CFG, eval: &mut dyn FnMut(&Expr) -> StateValue) -> bool {
    fn go(e: &Expr, bindings: &HashMap<&str, Vec<&Expr>>, depth: usize) -> bool {
        if depth == 0 {
            return true;
        }
        match e.peel_ts() {
            Expr::ObjectLit { .. }
            | Expr::ArrayLit { .. }
            | Expr::FnLit { .. }
            | Expr::New { .. }
            | Expr::NativeElem { .. }
            | Expr::CompApp { .. } => true,
            Expr::Var(v) => bindings
                .get(v.as_str())
                .is_some_and(|rhss| rhss.iter().any(|r| go(r, bindings, depth - 1))),
            Expr::BinOp { lhs, rhs, .. } => {
                go(lhs, bindings, depth - 1) || go(rhs, bindings, depth - 1)
            }
            _ => false,
        }
    }
    go(e, &local_bindings(cfg), 8)
        || matches!(
            eval(e).reference,
            crate::domains::Stability::PerRender | crate::domains::Stability::MayBeFresh
        )
}

/// The spellings that denote this expression's value: itself, and — when it is
/// a name the body renames — what it renames. Two expressions are the same
/// value when these sets meet, which is what lets `setSlot(clamped)` answer a
/// guard spelled `slot > max` and a guard spelled `slot < s` answer a write
/// spelled `setSlot(s)` in the same mechanism.
fn value_keys(e: &Expr, cfg: &CFG) -> Vec<String> {
    let mut out: Vec<String> = call_free_key(e).into_iter().collect();
    if let Expr::Var(v) = e.peel_ts()
        && let Some(bound) = crate::ir::bindings::binding_of(v, cfg)
        && let Some(k) = call_free_key(bound)
    {
        out.push(k);
    }
    out
}

/// Does the value written at a path of the slot contradict a guard that reads
/// that path?
///
/// `if (!id && sheet.leadId) setSheet({ leadId: null, open: false })` reaches
/// the write only while `sheet.leadId` is truthy, and leaves `null` there — so
/// the guard cannot hold again; `if (s.n === 0) setS({ n: 1 })` leaves `1`
/// where the guard wants `0` (#244). The whole-slot narrowing cannot see a
/// member: the slot is one abstract value, and `{ leadId: null, … }` is a
/// truthy reference. So the guard is narrowed on a fresh name standing for
/// the member, bound to the written literal: the engine's own narrowing,
/// read on the member instead of the slot.
///
/// Only a literal or an allocation is read, on either side, so the answer
/// never depends on which environment a body-local name would be looked up
/// in; a member the literal does not write, or writes after a spread, proves
/// nothing. The same question kills a ref's lazy init (`if (!ref.current)
/// ref.current = {}`, #228), the path read off the ref's `current`.
///
/// The object stays mutable once it sits in the slot: `others` answers what
/// the member writes into it store at a path (#252). The member holds the
/// join of the literal's and theirs, each a literal too, or the proof fails
/// closed.
pub(crate) fn write_settles_member<'m>(
    cond: &Expr,
    taken: bool,
    slot_path: &dyn Fn(&Expr) -> Option<Vec<String>>,
    written_expr: &Expr,
    others: &dyn Fn(&[String]) -> Option<Vec<&'m Expr>>,
    eval: &mut dyn FnMut(&Expr) -> StateValue,
) -> bool {
    use crate::ir::expr::BinOp::*;
    const MEMBER: &str = "__written_member";
    let member = || Box::new(Expr::Var(MEMBER.to_string()));
    // The operand the guard tests, and the guard rebuilt with the member in
    // its place, in the shape the narrowing reads (the name on the left).
    let (read, rebuilt) = match cond.peel_ts() {
        Expr::UnaryOp {
            op: UnaryOp::Not,
            arg,
        } => (
            arg.as_ref(),
            Expr::UnaryOp {
                op: UnaryOp::Not,
                arg: member(),
            },
        ),
        Expr::BinOp { op, lhs, rhs } => {
            let flipped = match op {
                Eq => Eq,
                Neq => Neq,
                LooseEq => LooseEq,
                LooseNeq => LooseNeq,
                Lt => Gt,
                Gt => Lt,
                Leq => Geq,
                Geq => Leq,
                _ => return false,
            };
            let (read, lit, op) = match (lhs.peel_ts(), rhs.peel_ts()) {
                (read, lit @ Expr::Lit(_)) => (read, lit, op.clone()),
                (lit @ Expr::Lit(_), read) => (read, lit, flipped),
                _ => return false,
            };
            (
                read,
                Expr::BinOp {
                    op,
                    lhs: member(),
                    rhs: Box::new(lit.clone()),
                },
            )
        }
        read => (read, Expr::Var(MEMBER.to_string())),
    };
    let Some(segs) = slot_path(read) else {
        return false;
    };
    let Some(at) = written_at(written_expr, &segs) else {
        return false;
    };
    // A function literal is not among them: written whole, it is an updater,
    // and what it stores is its return.
    let stored = |e: &Expr| {
        matches!(
            e.peel_ts(),
            Expr::Lit(_) | Expr::ObjectLit { .. } | Expr::ArrayLit { .. } | Expr::New { .. }
        )
    };
    let Some(others) = others(&segs) else {
        return false;
    };
    if !stored(at) || !others.iter().all(|e| stored(e)) {
        return false;
    }
    let value = others
        .iter()
        .fold(eval(at), |v, e| v.join(&eval(e.peel_ts())));
    let mut env = AbstractEnv::default();
    env.extend(MEMBER.to_string(), value);
    narrow_env_for_branch(&env, &rebuilt, taken)
        .lookup(MEMBER)
        .is_bottom_value()
}

/// The sub-expression the written value places at `segments`: the argument
/// itself for the bare slot, and one object-literal member per segment below
/// it. What that sub-expression *denotes* is [`value_keys`]' business.
fn written_at<'e>(written: &'e Expr, segments: &[String]) -> Option<&'e Expr> {
    let mut cur = written.peel_ts();
    for seg in segments {
        let Expr::ObjectLit { fields, .. } = cur else {
            return None;
        };
        cur = crate::ir::expr::object_member(fields, seg)?.peel_ts();
    }
    Some(cur)
}

/// Expand a guard `(cond, taken)` into the conjunction of operand facts it
/// implies, resolving lowered short-circuit temps.
///
/// `lower_logical` turns `a OP b` into `let t = a; Branch(t){ rhs: t = b }`,
/// so a branch on `Var(t)` hides the operands. Two polarities are exact
/// conjunctions over the lowered CFG semantics:
/// - `t = a || b` taken FALSE  ⇒ `a` falsy ∧ `b` falsy
/// - `t = a && b` taken TRUE   ⇒ `a` truthy ∧ `b` truthy
///
/// `t = a ?? b` is not expanded: `!(a ?? b)` holds when `a` is a falsy
/// non-nullish value and `b` never ran, so no conjunction over `b` follows.
/// The disjunctive polarities and anything unrecognised pass through
/// unexpanded.
fn expand_guard<'a>(
    cfg: &'a CFG,
    cond: &'a Expr,
    taken: bool,
    depth: usize,
    out: &mut Vec<(&'a Expr, bool)>,
) {
    if depth == 0 {
        out.push((cond, taken));
        return;
    }
    match cond {
        // `!e` flips the polarity of `e`.
        Expr::UnaryOp {
            op: UnaryOp::Not,
            arg,
        } => expand_guard(cfg, arg, !taken, depth - 1, out),
        Expr::Var(t) => {
            // Match the short-circuit diamond: one Let in a block that
            // branches on `t`, one Assign in a direct successor (the rhs).
            let mut let_site: Option<(BlockId, &Expr)> = None;
            let mut assign_site: Option<(BlockId, &Expr)> = None;
            let mut extra_bindings = false;
            for block in cfg.blocks.values() {
                for stmt in &block.stmts {
                    match stmt {
                        Stmt::Let { var, rhs, .. } if var == t => {
                            extra_bindings |= let_site.is_some();
                            let_site = Some((block.id, rhs));
                        }
                        Stmt::Assign { var, rhs, .. } if var == t => {
                            extra_bindings |= assign_site.is_some();
                            assign_site = Some((block.id, rhs));
                        }
                        _ => {}
                    }
                }
            }
            let (Some((let_block, a)), Some((rhs_block, b))) = (let_site, assign_site) else {
                out.push((cond, taken));
                return;
            };
            // Which side of the branch on `t` evaluates the rhs: the true side
            // for `&&`, the false side for `||`. (`??` branches on `t == null`,
            // not on `t`, and is never matched here.)
            let rhs_on_true = match &cfg.blocks.get(&let_block).map(|blk| &blk.term) {
                Some(Terminator::Branch {
                    cond: Expr::Var(v),
                    then_,
                    else_,
                    ..
                }) if v == t && !extra_bindings => {
                    if *then_ == rhs_block {
                        Some(true)
                    } else if *else_ == rhs_block {
                        Some(false)
                    } else {
                        None
                    }
                }
                _ => None,
            };
            let Some(rhs_on_true) = rhs_on_true else {
                out.push((cond, taken));
                return;
            };
            // `a && b` taken true ⇒ a truthy ∧ b truthy; `a || b` taken
            // false ⇒ a falsy ∧ b falsy.
            let conjunctive = rhs_on_true == taken;
            if conjunctive {
                expand_guard(cfg, a, taken, depth - 1, out);
                expand_guard(cfg, b, taken, depth - 1, out);
            } else {
                out.push((cond, taken));
            }
        }
        _ => out.push((cond, taken)),
    }
}
