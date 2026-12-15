use std::collections::{HashMap, HashSet};

use crate::{
    domains::{
        AbstractDomain, StateValue,
        stores::{AbstractEnv, Heap, MemoStore, StateStore},
    },
    ir::{
        ComponentId, SourceRange,
        cfg::CFG,
        expr::Expr,
        free_vars::AccessPath,
        hooks::{DepsArg, DepsList, HookEntry},
        types::{BlockId, HookLabel, Var},
    },
};

/// Provenance of a forced widening (ADR-019): which fixpoint iteration gave
/// up on convergence for a slot, and which effects were writing it then.
/// Feeds the `infinite-loop` / `widening-info` witness chains (`Step::Widen`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WidenEvent {
    /// Outer fixpoint iteration at which the slot was widened (first time).
    pub iteration: usize,
    /// Effects whose pass wrote this slot during the widening iteration.
    /// Empty when the growth came from render or handlers only.
    pub writers: Vec<HookLabel>,
}

/// What kind of symbol was inlined into a component's CFG (ADR-019).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineKind {
    /// A custom hook expanded by `expand_custom_hooks`.
    Hook,
    /// A utility function spliced by `expand_utility_calls`.
    Utility,
}

/// One symbol inlined into the component during analysis: feeds
/// `Step::Resolve` witness steps ("`useMedia` was inlined from ./hooks.ts"),
/// and lets rules know spans inside the CFG may point into `from`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineOrigin {
    pub name: String,
    /// File the inlined body came from.
    pub from: std::path::PathBuf,
    pub kind: InlineKind,
    /// The variable the call's value was bound to, which the splice rebinds
    /// to the body's return: the only place the call survives for a lowering
    /// temp (`__call_N`, `__hook_N`), whose message name is that call.
    pub bound: Option<crate::ir::Var>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookKind {
    State,
    Effect,
    Memo,
    Callback,
    Ref,
    Custom,
    Handler,
}

/// Where a hook was called in the render CFG.
///
/// `block_id` is the block containing the hook's binding statement (StateVal,
/// MemoVal, CallbackVal) in the render CFG.  For Effect hooks, which emit no
/// statement in the render CFG, `block_id` defaults to the CFG entry.
#[derive(Debug, Clone)]
pub struct HookCallInfo {
    pub label: HookLabel,
    pub kind: HookKind,
    pub block_id: BlockId,
    /// Source location of the hook call site (e.g. `useState(0)`), if available.
    pub span: Option<SourceRange>,
    /// The engine has no information about this hook's internals — it could
    /// neither inline a body nor apply a summary. What
    /// `analysis-limit/unknown-hook` reports.
    ///
    /// Distinct from `kind == Custom`, which is what that Info used to key on:
    /// a *summarized* library hook is a custom hook whose abstraction is known,
    /// and it keeps its row so rules-of-hooks checks can see the call site.
    pub opaque: bool,
}

/// Captured information about a JSX event handler entry point.
#[derive(Debug, Clone)]
pub struct HandlerInfo {
    pub label: HookLabel,
    /// DOM event name without "on" prefix, lowercased: "click", "change"…
    pub event: String,
    /// Variables used in the handler body but not locally defined within it.
    pub free_vars: HashSet<Var>,
    /// Source location of the JSX `onX={fn}` prop, if available.
    pub span: Option<SourceRange>,
}

/// Captured information about a hook body with deps (useEffect, useMemo, useCallback)
/// for dep-checking rules.
#[derive(Debug, Clone)]
pub struct EffectInfo {
    pub label: HookLabel,
    /// Which hook this info came from (Effect / Memo / Callback).
    pub kind: HookKind,
    /// Access paths read in the body but not locally defined within it —
    /// member-chain granular (`x.a`, not just `x`) so `missing-deps` matches
    /// a dep against the exact field used (TODO.md F1b).
    pub free_paths: HashSet<AccessPath>,
    /// The subset of `free_paths` that occurs *only* inside a sub-expression
    /// the deps array names verbatim — `searchParams.get` where the list holds
    /// `searchParams.get("sort")`. Covered by construction, and kept apart from
    /// `free_paths` because a consumer of this hook's value asks the other
    /// question: what the closure *holds* still includes a pinned read.
    pub deps_pinned: HashSet<AccessPath>,
    /// Deps argument as the IR could read it — see [`DepsArg`], whose three
    /// states are three different facts. One field rather than a list plus a
    /// present-flag: the two could disagree, and the reading they used to
    /// disagree about (an unreadable argument shown as an empty array that is
    /// definitely present) was wrong in both directions.
    pub deps: DepsArg,
    /// Source location of the hook call site, if available.
    pub span: Option<SourceRange>,
}

impl EffectInfo {
    /// `true` when the caller passed a deps argument at all — a written `[]`,
    /// and also one the engine could not read. Only the absent argument makes
    /// a hook re-run on every render, and that is the question this answers.
    pub fn has_deps_array(&self) -> bool {
        self.deps.is_declared()
    }

    /// `true` when the hook is gated by a deps list the engine cannot see one
    /// element of. Such a hook can go stale exactly like one with an
    /// incomplete array, so a rule must check it with *nothing* covered rather
    /// than skip it.
    pub fn deps_are_opaque(&self) -> bool {
        matches!(self.deps, DepsArg::Opaque(_))
    }

    /// Every deps element the IR can see, in declared order; empty when there
    /// is no readable list. Use it to make a rule **fire** — each element
    /// over-approximates what it stands for, so a truncated list is safe here.
    /// To make a rule *stop*, use [`EffectInfo::covering_deps`] instead.
    pub fn declared_deps(&self) -> &[Expr] {
        self.deps.list().map_or(&[], DepsList::as_slice)
    }

    /// The entries that actually cover a read — [`DepsList::covering`], and
    /// empty when no list was written. This is what a suppression must ask
    /// for: a flattened `[...rows]` declares `rows[0], rows[1], …` and never
    /// `rows`, so crediting the source would silence a stale capture. The
    /// elements written beside the spread still cover their own reads.
    pub fn covering_deps(&self) -> std::borrow::Cow<'_, [Expr]> {
        self.deps.covering()
    }

    /// How many dependencies the source array declares, when the engine knows.
    /// `None` for an absent or unreadable argument — neither has an arity to
    /// compare against. An elision keeps the arity exact; only a spread leaves
    /// a lower bound, which [`EffectInfo::deps_at_least`] carries.
    pub fn deps_arity(&self) -> Option<usize> {
        self.deps.list().and_then(|l| l.arity.exact())
    }

    /// The guaranteed lower bound on the declared arity, when a list was
    /// written. Always available for a list, and what lets an open-ended one
    /// still refute an arity claim instead of refusing every one.
    pub fn deps_at_least(&self) -> Option<usize> {
        self.deps.list().map(|l| l.arity.at_least())
    }
}

#[derive(Debug, Clone)]
pub struct AnalysisResult<D: AbstractDomain> {
    /// The component this result belongs to. Rules re-evaluating expressions
    /// against the result use it as the `AnalysisCtx` component (state-slot
    /// provenance).
    pub component: ComponentId,
    /// The component's defining file — registry-resolution key for witness
    /// producers (`witness::resolve_and_classify`, ADR-019). Empty for
    /// hand-built IR (unit tests).
    pub file: std::path::PathBuf,
    /// The component's props parameter binding (`props`, or the `__pN` temp
    /// for a destructured parameter). Root of prop-owned objects for rules
    /// that chase reference identity (state-mutation).
    pub param: Var,
    /// Props whose declared TypeScript type is a DOM interface — mutating
    /// them is imperative DOM manipulation, exempt from state-mutation.
    pub dom_props: std::sync::Arc<HashSet<Var>>,
    /// The file's module-level `const` bindings — the same table the engine
    /// seeded the initial env from, carried through so the rules layer reads
    /// one source of truth. Its `Context` rows are the only proof available
    /// that `<X.Provider>` is a React context provider. Empty for hand-built IR.
    pub module_consts: std::sync::Arc<HashMap<Var, crate::ir::ModuleConstInit>>,
    pub state_store: StateStore<D>,
    /// What each `useState` slot is seeded with, its init evaluated once in
    /// the entry scope, before any write joins in: where a step proof counts
    /// from (#144), which the widened `state_store` has lost.
    pub state_init: StateStore<D>,
    pub memo_store: MemoStore<D>,
    /// Abstract environment at the entry of the render CFG: props and module
    /// constants bound.
    pub render_entry: AbstractEnv<D>,
    /// Abstract environment at the *exit* of each render-CFG block.
    pub block_states: HashMap<BlockId, AbstractEnv<D>>,
    /// Abstract environment at the *exit* of each block, per effect body CFG.
    /// Populated at convergence (overwritten each iteration; last write is final).
    pub effect_block_states: HashMap<HookLabel, HashMap<BlockId, AbstractEnv<D>>>,
    pub hook_calls: Vec<HookCallInfo>,
    pub effect_info: HashMap<HookLabel, EffectInfo>,
    /// Abstract environment at the *exit* of each block, per JSX handler body CFG.
    /// Populated at each fixpoint iteration; last iteration's values survive.
    pub handler_block_states: HashMap<HookLabel, HashMap<BlockId, AbstractEnv<D>>>,
    pub handler_info: HashMap<HookLabel, HandlerInfo>,
    /// Labels whose state was widened to force convergence, with the
    /// provenance of each widening (iteration, writing effects) — ADR-019.
    pub widen_trace: HashMap<HookLabel, WidenEvent>,
    /// Symbols (custom hooks, utilities) inlined into this component's CFGs
    /// during analysis, with their source file (ADR-019).
    pub inline_origins: Vec<InlineOrigin>,
    /// Joined abstract return value of each inline `FnLit` argument of an
    /// unexpanded custom hook, keyed by `(hook label, argument index)`
    /// (ADR-023 §3 amendment: computed during analysis, where the context
    /// exists; `api/query.rs` owns only the verdict type and the reader).
    ///
    /// Program-point argument: the body runs with its params bound to ⊤ and
    /// only module consts in scope — every other capture reads the env-miss
    /// default (⊤), which over-approximates the value at *any* program point,
    /// so no invocation timing can make the stored value an under-approximation.
    /// Absent key = not an inline `FnLit` (Var-bound, imported) → `Unknown`.
    pub custom_arg_returns: HashMap<(HookLabel, usize), D>,
    pub render_cfg: CFG,
    /// Original hook entries needed by rules that inspect effect body CFGs.
    pub hooks: Vec<HookEntry>,
    /// Provenance row per hook call in `hooks` (ADR-023 step 1):
    /// `label → (origin hook, source, direct|inlined)`. Inlined custom hooks'
    /// rows are merged in by `expand_custom_hooks` with `inlined: true`, so a
    /// rule can tell a direct `useLayoutEffect` call from one reached through
    /// a wrapper. Empty for hand-built IR.
    pub hook_provenance: Vec<crate::ir::hooks::HookProvenance>,
    /// The render calls a library hook that subscribes the component to the
    /// store (ADR-046, [`crate::registry::HookSummary::reads_store`]): a
    /// write of the store re-renders it.
    pub reads_store: bool,
    /// The render names that hold what a `useDeferredValue` is given. While
    /// one is new at each render, React renders the component again after
    /// every render it starts, one its state did not change included (#558).
    pub deferred: Vec<Var>,
    /// The package imports the component's code reads that a summary names
    /// a store writer (`import { mutate } from "swr"`), each bound to that
    /// summary: the outermost scope a mover's name is resolved in.
    pub store_exports: HashMap<Var, Expr>,
    /// The package imports the component's code reads that return their
    /// first argument (`queryOptions` of TanStack Query, #296): a call of one
    /// is its argument.
    pub identity_exports: std::collections::HashSet<Var>,
    /// The slot → writers relation (ADR-027 §1): one row per (region,
    /// alias-resolved setter variable, sync-vs-nested) with a witness span,
    /// `region` lexical-exact and `phase` a MAY verdict (⊤ = `Unknown`).
    /// Computed once at convergence over the post-expansion CFGs. Empty for
    /// hand-built IR.
    pub slot_writers: Vec<crate::engine::setters::SlotWriter>,
    /// The slot → seeds relation (#106, ADR-031): one row per (state slot,
    /// prop path its `useState` initializer reads), carrying a syntactic sync
    /// verdict folded from `slot_writers` and the effects' declared deps.
    /// Computed at convergence in the same slice as `slot_writers`. Empty for
    /// hand-built IR.
    pub slot_seeds: Vec<crate::engine::seeds::SlotSeed>,
    /// The callback-registration relation (#111, ADR-034): one row per call in
    /// an effect body that hands a callback to something outliving the effect,
    /// carrying the registrar, its firing and timing columns, the callback as
    /// written, and whether the effect's cleanup tears it back down. Computed
    /// at convergence in the same slice as `slot_writers`. Empty for
    /// hand-built IR.
    pub registrations: Vec<crate::engine::registrations::Registration>,
    /// The effect-trigger relation (ADR-042 §3): one row per (effect or memo,
    /// dep index, qualified slot) with the must-rerun bit `exact` — a memo's
    /// list gates its body as an effect's does (#249). Computed at
    /// convergence in the same slice as `slot_writers`. Empty for hand-built
    /// IR.
    pub effect_triggers: Vec<crate::engine::triggers::EffectTrigger>,
    /// The re-run class of every effect and memo, computed with
    /// `effect_triggers`: whether it runs once per mount, when a slot of its
    /// rows moves, or after every render. Read it through
    /// [`AnalysisResult::rerun`].
    pub effect_reruns: HashMap<HookLabel, crate::engine::triggers::Rerun>,
    /// The effects and memos a dep of which may move with the props, beside
    /// the rows: the churn graph's props node is among their triggers (#207).
    pub effect_props: std::collections::HashSet<HookLabel>,
    /// The effects and memos a dep of which is read from a context that
    /// moves only when a provider renders, with the components that build
    /// the providers: the props node of each is among their triggers (#423).
    pub effect_providers: HashMap<HookLabel, std::collections::BTreeSet<crate::ir::ComponentId>>,
    /// Number of outer fixpoint iterations before convergence.  Useful for
    /// --verbose output and for Info diagnostics about analysis depth.
    pub iterations: usize,
    /// Final heap after convergence: allocation-site → HeapValue (Fn/Obj).
    ///
    /// Primarily used by rules (e.g. `CrossSetterInRender`) to resolve Loc
    /// variables in `block_states` to their function bodies and captured envs.
    /// Defaults to `Heap::new()` for components analyzed without initial heap context.
    pub heap: Heap,
    /// The call relation (ADR-047): per call id, what the fixpoint's
    /// evaluations of it may run — setters, bodies, escapes — joined over
    /// passes and contexts. The program's whole relation, shared by every
    /// result of a program analysis (a closure of this component may run in
    /// another's analysis); this analysis's own for a component analysed
    /// alone.
    pub calls: std::sync::Arc<crate::engine::CallRelation>,
    /// Every listener position of the program (#407), as `calls` is the
    /// program's: what a dispatch in a body of this component may run.
    pub(crate) listeners: std::rc::Rc<crate::engine::listeners::Listeners>,
    /// What the relations above (`slot_writers` … `effect_props`) are
    /// computed from, while they are not: an inter-component analysis leaves
    /// them to the program analysis, which computes them for the result it
    /// keeps. `None` once they are.
    pub(crate) relations_pending: Option<Box<crate::engine::fixpoint::RelationInputs>>,
}

impl<D: AbstractDomain> AnalysisResult<D> {
    /// Join the abstract exit envs of all `Return`-terminated blocks of the
    /// render body.
    pub fn exit_env(&self) -> AbstractEnv<D> {
        crate::domains::interp::exit_env_of(&self.render_cfg, &self.block_states)
            .unwrap_or_else(AbstractEnv::bottom)
    }

    /// The re-run class of effect or memo `label` (`engine::triggers`), `None`
    /// when it names neither. A result built without the relation (hand-built
    /// IR) still answers what the deps argument's shape decides, and reads a
    /// written list as `OnSlots`.
    pub fn rerun(&self, label: HookLabel) -> Option<crate::engine::triggers::Rerun> {
        use crate::engine::triggers::Rerun;
        if let Some(r) = self.effect_reruns.get(&label) {
            return Some(*r);
        }
        self.hooks.iter().find_map(|h| match h {
            HookEntry::Effect { label: l, deps, .. } | HookEntry::Memo { label: l, deps, .. }
                if *l == label =>
            {
                Some(Rerun::of_shape(deps).unwrap_or(Rerun::OnSlots))
            }
            _ => None,
        })
    }
}

impl AnalysisResult<StateValue> {
    /// The names no deps array should list, whatever their value: what a
    /// React `useEffectEvent` hands back (#273). A setter or a ref is exempt
    /// by its value, which is stable; an effect event's is not, yet a stale
    /// copy of it runs the latest render's function.
    pub fn deps_exempt_names(&self) -> std::collections::HashSet<crate::ir::types::Var> {
        crate::engine::setters::effect_event_names(
            &self.render_cfg,
            &self.hooks,
            &self.hook_provenance,
        )
    }
}
