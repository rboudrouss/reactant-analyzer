use std::cell::RefCell;

use crate::{
    domains::{
        AbstractDomain, StateValue,
        stores::{
            AbstractEnv, EnvVal, Heap, HeapValue, Members, MemoStore, Path, SharedStateStore,
            Sites, StateStore,
        },
    },
    engine::{
        AnalysisResult, AnalysisStats, ComponentCache, ComponentCallGraph, ComponentRegistry,
        HookRegistry, ProgramReducers, Reducer, Reducers, fixpoint::Config,
    },
    ir::{
        ComponentId,
        component::{ComponentIR, RefPassing},
        expr::{FORWARDED_REF_KEY, is_synthetic_key},
    },
};

// ── AnalyzeChildFn ─────────────────────────────────────────────────────────────

/// Function pointer for inlining a child component's analysis. Breaks the
/// circular dep between `domains::transfer` and `engine::fixpoint`.
pub type AnalyzeChildFn = fn(
    &ComponentIR,
    ComponentId,
    AbstractEnv<StateValue>,
    Heap,
    &InterCtx<'_>,
) -> AnalysisResult<StateValue>;

// ── QueryContext trait ────────────────────────────────────────────────────────

/// Cross-domain context passed to every Transfer method for abstract-state queries.
pub trait QueryContext {
    /// Body CFG of a `useCallback` hook, if the context knows it. Lets the
    /// interpreter execute calls through a callback-bound variable
    /// (`const cb = useCallback(...); ...; cb()`): the rewrite to
    /// `CallbackVal(label)` moved the body out of the expression tree, so it
    /// is not reachable through the heap like a plain FnLit.
    fn callback_body(
        &self,
        _label: crate::ir::types::HookLabel,
    ) -> Option<std::sync::Arc<crate::ir::cfg::CFG>> {
        None
    }

    /// The closure at `site` is the callback of a hook of `component` that is
    /// one of React's own, run as its model: React's frames are no code of
    /// the program, and cost none of its inlining budget.
    fn is_model_site(&self, _component: ComponentId, _site: crate::ir::types::ExprId) -> bool {
        false
    }

    /// The `useCallback` hook `label` of the component, if the context
    /// knows it: where one recompute of it points a value read before the
    /// first recompute ran (#340).
    fn callback(&self, _label: crate::ir::types::HookLabel) -> Option<&crate::ir::HookEntry> {
        None
    }

    /// The reducer of slot `(owner, label)` if it is a `useReducer` slot:
    /// a write through its `dispatch` stores `reducer(state, action)`.
    fn reducer(&self, _owner: ComponentId, _label: crate::ir::types::HookLabel) -> Option<Reducer> {
        None
    }

    /// May some dispatch of the program (`dispatchEvent`, `focus()`, #219)
    /// fire the event `event` (any event when `None`) at a listener
    /// registered for it (#422)? Such a listener may then run in the pass
    /// that registers it.
    fn dispatches(&self, _event: Option<&str>) -> bool {
        false
    }

    /// The arguments of the custom hook `label` when the fixpoint did not
    /// inline it: its call hands them to code the analysis does not see
    /// (#254).
    fn hook_args(&self, _label: crate::ir::types::HookLabel) -> &[crate::ir::expr::Expr] {
        &[]
    }

    /// What the call of hook `label` reads in the render as its entry keeps
    /// it written, outside any function: a deps list, an initial value, a
    /// custom hook's arguments. Its calls run in render statements ahead of
    /// the hook (#193), its member reads only at the hook's call (#321).
    fn hook_reads(&self, _label: crate::ir::types::HookLabel) -> &[crate::ir::expr::Expr] {
        &[]
    }

    /// The call whose result the name `var` is bound to: one a hook's entry
    /// keeps as written, whose body was spliced into the render (#561).
    fn result_of(&self, _var: &str) -> Option<crate::ir::types::ExprId> {
        None
    }

    /// The module bindings (their anchors, [`crate::engine::ModuleScope`])
    /// the name `name` may denote in this component's bodies (#335): none
    /// for a name it declares, an import of a package, a global.
    fn module_binding(&self, _name: &str) -> &[crate::ir::types::ExprId] {
        &[]
    }

    /// The name `name`, read free in this component's bodies, is a package
    /// import ([`crate::engine::ModuleScope::packages`]). `false` unless the
    /// context knows.
    fn package_import(&self, _name: &str) -> bool {
        false
    }

    /// No write of the program has a receiver rooted at a package import
    /// ([`crate::engine::ModuleScope::packages_intact`]): what a package
    /// import reads is that package's code. `false` unless the context
    /// knows.
    fn packages_intact(&self) -> bool {
        false
    }

    /// The run declares that a package component calls its function props
    /// only from an event handler
    /// ([`crate::assumptions::Assumption::PackagePropsRunOnEvents`],
    /// ADR-048). `false` unless the context knows.
    fn package_props_run_on_events(&self) -> bool {
        false
    }

    /// The run declares both package assumptions: a package component calls
    /// its function props only from a user's event, which no event the
    /// program fires reaches
    /// ([`crate::assumptions::Assumptions::package_props_run_on_user_events`]).
    /// `false` unless the context knows.
    fn package_props_run_on_user_events(&self) -> bool {
        false
    }

    /// The global `name` of the builtin table, read free, is the language's
    /// ([`crate::engine::ModuleScope::builtin_global`], #391). `false`
    /// unless the context knows.
    fn builtin_global(&self, _name: &str) -> bool {
        false
    }

    /// The function the value of the hook `label` the fixpoint did not
    /// inline calls, when it hands back one that runs its argument: React's
    /// `useEffectEvent` (#320). A call through the value runs that function.
    fn hands_back(&self, _label: crate::ir::types::HookLabel) -> Option<&crate::ir::expr::Expr> {
        None
    }

    /// The analysis runs in a program that resolves this component's
    /// elements to the components it analyses, even in a pass that does not
    /// analyse them again: there an element's child is unseen only where its
    /// resolution says so. `false`: no child is analysed, every element's is
    /// code the analysis does not see (#325).
    fn resolves_children(&self) -> bool {
        false
    }

    /// The cell the hook `label` reads: React's `useContext` of a context
    /// only the program reads and provides (#28).
    fn context_read(
        &self,
        _label: crate::ir::types::HookLabel,
    ) -> Option<&crate::engine::contexts::ContextCell> {
        None
    }

    /// The context an element `element` (stamped `origin`) provides, when
    /// only the program reads it (#28): `<X.Provider>`, or `<X>`.
    fn provided_context(
        &self,
        _element: &str,
        _origin: Option<&crate::ir::ElementOrigin>,
    ) -> Option<&crate::ir::ContextId> {
        None
    }

    /// A provider element of `context` that `component` builds, at `at`, is
    /// given `val`, whose objects `heap` holds: what the context's cell is
    /// filled from.
    fn provide(
        &self,
        _context: &crate::ir::ContextId,
        _component: ComponentId,
        _at: Option<crate::ir::SourceRange>,
        _val: &EnvVal<StateValue>,
        _heap: Heap,
    ) {
    }
}

// ── NullCtx ───────────────────────────────────────────────────────────────────

/// No-op context: returns `Top` for every query. Used in tests and as recursion base.
pub struct NullCtx;

impl QueryContext for NullCtx {}

// ── InterCtx ──────────────────────────────────────────────────────────────────

/// Inter-component analysis context, threaded through the analysis when doing
/// top-down inlining across component boundaries.
///
/// Uses `RefCell` for all mutable shared state so that `InterCtx` can be passed
/// as a shared `&InterCtx` reference avoiding nested `&mut` lifetime issues while
/// still allowing mutation through `borrow_mut()`.
pub struct InterCtx<'a> {
    pub registry: &'a ComponentRegistry,
    pub cache: &'a RefCell<ComponentCache>,
    pub shared_state: &'a RefCell<SharedStateStore>,
    /// Every `useReducer` slot's reducer, registered by its owner: what a
    /// child's write through a parent's `dispatch` stores.
    pub reducers: &'a ProgramReducers,
    pub call_graph: &'a RefCell<ComponentCallGraph>,
    pub stats: &'a RefCell<AnalysisStats>,
    /// All analysis results accumulated across the entire program analysis.
    /// A child's is its analysis under [`InterCtx::inputs`]: every call
    /// site's props at once (#175).
    pub results: &'a RefCell<std::collections::HashMap<ComponentId, AnalysisResult<StateValue>>>,
    /// Per child, the join of the inputs of every call site analysed so
    /// far: what its entry in `results` was computed under.
    pub inputs: &'a RefCell<std::collections::HashMap<ComponentId, ChildInput>>,
    /// Per element, the join of the inputs it handed its child: what the
    /// child is re-analysed under once phase 1 is over, to keep the facts the
    /// join above loses ([`crate::engine::SiteFacts`]).
    pub site_inputs: &'a RefCell<std::collections::HashMap<SiteKey, ChildInput>>,
    /// A re-analysis under one call site's input, for the facts it keeps and
    /// nothing else. Its input is below the one its result was stored under,
    /// so what it would hand its children and write into other components'
    /// slots is already recorded: it records nothing, and analyses no child.
    pub probe: bool,
    /// Components currently being analyzed (for recursion detection).
    pub call_stack: RefCell<Vec<ComponentId>>,
    /// The component being analyzed at this level.
    pub component: ComponentId,
    /// Analysis config (widen_threshold etc.).
    pub config: &'a Config,
    /// Callback provided by `engine::fixpoint` to inline a child component's analysis.
    pub analyze_child: AnalyzeChildFn,
    /// User-defined custom hook registry for inlining (None = no inlining).
    pub hook_registry: Option<&'a HookRegistry>,
    /// What the bodies of the whole program do: whether one fires event
    /// listeners itself (#219), the names they write (#224).
    pub program: &'a crate::engine::ProgramFacts,
    /// Per component, its closures a component below it let escape and left
    /// for it to run (`interp::run_escaped`): from then on
    /// they are escaped in every analysis of their owner.
    pub handed: &'a RefCell<HandedBack>,
    /// The child each props object is the input of
    /// ([`InterCtx::props_object`]): the owner L3's walk reads for a site no
    /// component's range holds ([`InterCtx::site_owner`], ADR-049).
    pub props_owners: &'a RefCell<PropsOwners>,
}

/// Per owner, the closures handed back to it ([`InterCtx::handed`]).
pub type HandedBack =
    std::collections::HashMap<ComponentId, std::collections::BTreeSet<crate::ir::types::ExprId>>;

/// Per props object, the child it is the input of ([`InterCtx::props_owners`]).
///
/// A run-wide table on the `InterCtx`, beside the input tables that mint the
/// ids (`inputs`, `site_inputs`): one entry per child input, written once
/// and read by the walk alone. On the heap it would be cloned, joined and
/// keyed with every cell for a fact that never changes; a thread-local
/// would outlive the analysis on a thread that runs many (the tests, the
/// wasm build).
pub type PropsOwners = std::collections::HashMap<crate::ir::types::ExprId, ComponentId>;

impl<'a> InterCtx<'a> {
    /// A new props object, the input of `child`: a fresh site, which no
    /// component's range holds, recorded as `child`'s.
    pub fn props_object(&self, child: ComponentId) -> crate::ir::types::ExprId {
        let id = crate::ir::types::ExprId::fresh();
        self.props_owners.borrow_mut().insert(id, child);
        id
    }

    /// The component site `id` belongs to: the one whose range holds it, or
    /// the child whose input the props object at `id` is.
    pub fn site_owner(&self, id: crate::ir::types::ExprId) -> Option<ComponentId> {
        ComponentId::site_owner(id).or_else(|| self.props_owners.borrow().get(&id).copied())
    }

    /// Create a child context for inlining a nested component.
    /// Shares all RefCell state; new call_stack with parent pushed.
    pub fn child(&self, child: ComponentId) -> InterCtx<'a> {
        let mut new_stack = self.call_stack.borrow().clone();
        new_stack.push(self.component);
        InterCtx {
            registry: self.registry,
            cache: self.cache,
            shared_state: self.shared_state,
            reducers: self.reducers,
            call_graph: self.call_graph,
            stats: self.stats,
            results: self.results,
            inputs: self.inputs,
            site_inputs: self.site_inputs,
            probe: self.probe,
            call_stack: RefCell::new(new_stack),
            component: child,
            config: self.config,
            analyze_child: self.analyze_child,
            hook_registry: self.hook_registry,
            program: self.program,
            handed: self.handed,
            props_owners: self.props_owners,
        }
    }

    pub fn is_recursive(&self, id: ComponentId) -> bool {
        self.call_stack.borrow().contains(&id) || self.component == id
    }

    /// Analyse this context's component under `input`: its props object,
    /// with the heap the props reach, so the child resolves a member read
    /// through it.
    pub fn analyze_under(&self, ir: &ComponentIR, input: ChildInput) -> AnalysisResult<StateValue> {
        let mut env = AbstractEnv::bottom();
        let mut heap = input.heap;
        // A spread prop (`{...rest}`, kept under its synthetic key) may pass
        // any member.
        let spread = input.props.keys().any(|k| is_synthetic_key(k));
        let mut passed = input.props;
        // How React hands the element's `ref` over (#64): a `forwardRef`
        // render gets it second and its props without it, which the
        // preamble reads from the member it is kept under; a function that
        // may be one gets `undefined` or the element's.
        match ir.ref_passing {
            RefPassing::Prop => {}
            RefPassing::Argument => {
                let undefined = || EnvVal::Val(StateValue::undefined());
                // An element with no spread that passes no `ref` passes
                // `undefined`; with one, the spread may carry it.
                if let Some(r) = passed.remove("ref").or_else(|| (!spread).then(undefined)) {
                    passed.insert(FORWARDED_REF_KEY.to_string(), r);
                }
                passed.insert("ref".to_string(), undefined());
            }
            RefPassing::Either => {
                if let Some(r) = passed.get_mut("ref") {
                    *r = r.join(&EnvVal::Val(StateValue::undefined()));
                }
            }
        }
        let mut props = match spread {
            true => Members::at_least(passed),
            false => Members::exactly(passed),
        };
        // React builds it: a plain object (#336).
        props.plain = true;
        heap.insert(input.props_id, HeapValue::Obj(props));
        env.bind_locs(
            ir.param.clone(),
            Some(crate::domains::stores::Sites::closed([input.props_id])),
        );
        (self.analyze_child)(ir, self.component, env, heap, self)
    }
}

/// One element: `(child, caller, span)`.
pub type SiteKey = (
    ComponentId,
    ComponentId,
    Option<crate::ir::source_range::SourceRange>,
);

/// What a child's analysis depends on: its props, and the heap they reach,
/// under one props object per child so that two call sites' inputs join
/// (#175).
#[derive(Debug, Clone)]
pub struct ChildInput {
    pub props_id: crate::ir::types::ExprId,
    pub props: std::collections::HashMap<crate::ir::types::Symbol, EnvVal<StateValue>>,
    pub heap: Heap,
}

impl ChildInput {
    /// Either site's input. A prop one site does not pass is `undefined`
    /// there.
    pub fn join(
        &self,
        props: &std::collections::HashMap<crate::ir::types::Symbol, EnvVal<StateValue>>,
        heap: &Heap,
    ) -> Self {
        let absent = EnvVal::Val(StateValue::undefined());
        let mut joined = self.props.clone();
        for (k, v) in props {
            let mine = self.props.get(k).unwrap_or(&absent);
            joined.insert(k.clone(), mine.join(v));
        }
        for (k, v) in joined.iter_mut() {
            if !props.contains_key(k) {
                *v = v.join(&absent);
            }
        }
        ChildInput {
            props_id: self.props_id,
            props: joined,
            heap: self.heap.join(heap),
        }
    }

    /// Is a site's input below this one: the child's analysis under it
    /// already covers the site?
    pub fn covers(
        &self,
        props: &std::collections::HashMap<crate::ir::types::Symbol, EnvVal<StateValue>>,
        heap: &Heap,
    ) -> bool {
        let absent = EnvVal::Val(StateValue::undefined());
        props
            .iter()
            .all(|(k, v)| self.props.get(k).is_some_and(|mine| v.leq(mine)))
            && self
                .props
                .iter()
                .filter(|(k, _)| !props.contains_key(*k))
                .all(|(_, mine)| absent.leq(mine))
            && heap.leq(&self.heap)
    }
}

// ── AnalysisCtx ───────────────────────────────────────────────────────────────

/// Bundle of mutable analysis state threaded through `Transfer` methods.
///
/// Replaces the five separate `(env, state, memo, heap, ctx)` parameters.
/// `env` is kept as a separate parameter since its mutability and lifetime
/// differ between `eval_expr` (`&`) and `exec_stmt` (`&mut`).
pub struct AnalysisCtx<'a, D: AbstractDomain> {
    /// The component under analysis. An analysis is always the analysis of
    /// SOME component — intra or inter — so this is not an `Option`:
    /// state-slot provenance (`Versioned` labels, `SetterVal`) always carries
    /// the real owner. A hand-built IR analysed on its own carries
    /// [`ComponentId::SYNTHETIC`].
    pub component: ComponentId,
    pub state: &'a mut StateStore<D>,
    /// Read-only: a pass reads memo values, and only the fixpoint, between
    /// passes, recomputes them.
    pub memo: &'a MemoStore<D>,
    /// Read-only: the component's own state when this pass began, which an
    /// updater or a reducer reads as its current value along with `state`.
    /// A pass that starts from ⊥ to collect only its writes (the pure-writes
    /// re-run) still reads the converged state here. `None`: `state` is all
    /// the pass knows.
    pub start: Option<&'a StateStore<D>>,
    pub heap: &'a mut Heap,
    pub query: &'a dyn QueryContext,
    /// Optional inter-component context. `None` = intra-component analysis only.
    pub inter: Option<&'a InterCtx<'a>>,
    /// How a loop in any body this context runs is widened — a hook body and
    /// every closure it executes share one policy, because they share one
    /// solver.
    pub widening: Widening<'a>,
    /// The solver's tables of the closures the fixpoint runs, kept across
    /// its passes; `None` computes them at each run.
    pub plans: Option<&'a crate::domains::interp::Plans>,
    /// Where every call this context evaluates is recorded (ADR-047): the
    /// fixpoint's passes. `None` records nothing: a probe, an evaluation
    /// outside any fixpoint (a seed, a relation's replay).
    pub calls: Option<&'a RefCell<crate::engine::CallRelation>>,
    /// What each call of a local function this context ran returned (#333).
    pub returns: Returns<D>,
    /// This context evaluates a render: the render body and what it runs
    /// synchronously, a memo's body, a ref's initial value. A function
    /// `useEffectEvent` hands back throws when called there, so no call of
    /// one is sure to run its body ([`Heap::is_event`]).
    pub render: bool,
    /// This context runs closures code the analysis does not see may call
    /// (`run_escaped`): at a time it does not know (during a render
    /// included), with arguments it does not know. A call only such runs
    /// evaluate is no certain write of any region, so the call relation never
    /// makes its row `sure` (ADR-047 §7).
    pub escaped: bool,
    /// The statement (or terminator) the pass is evaluating: where a member
    /// read or write that may run an accessor, or hands a value over, is
    /// anchored in the call relation (#337, #390). The solver sets its span;
    /// its body is the component's own at the start, and the body a closure
    /// is reached at while it runs ([`StmtAt::of_site`]).
    ///
    /// [`StmtAt::of_site`]: crate::engine::calls::StmtAt::of_site
    pub stmt: crate::engine::calls::StmtAt,
    /// The calls the running body is nested in: which run of it allocates
    /// what its literals evaluate to ([`Heap::alloc_fn`]).
    pub path: Path,
}

/// What each call of a local function a pass ran returned, by call site
/// (#333): the join over the call's evaluations of what its bodies returned
/// and where it points, with ⊤ for an evaluation that ran no body. The value
/// of the call in every position — a member, an argument, a callee, a return
/// — where a `let` is not there to bind it.
///
/// Recorded by the effect walk, which runs the call before any reader of its
/// value in the same statement; read, never recomputed. A call no evaluation
/// of which ran a body has no entry: the evaluator's value stands.
pub struct Returns<D> {
    ran: std::collections::HashMap<crate::ir::types::ExprId, EnvVal<D>>,
    unresolved: std::collections::HashSet<crate::ir::types::ExprId>,
}

impl<D> Default for Returns<D> {
    fn default() -> Self {
        Returns {
            ran: Default::default(),
            unresolved: Default::default(),
        }
    }
}

impl<D: AbstractDomain> Returns<D> {
    /// One evaluation of the call at `id` returned `returned`; `None` when it
    /// ran no body.
    pub fn record(&mut self, id: crate::ir::types::ExprId, returned: Option<&EnvVal<D>>) {
        match returned {
            Some(v) => {
                let joined = match self.ran.get(&id) {
                    Some(old) => old.join(v),
                    None => v.clone(),
                };
                self.ran.insert(id, joined);
            }
            None => {
                self.unresolved.insert(id);
            }
        }
    }

    /// The value of the call at `id`, when some evaluation ran a body.
    pub fn get(&self, id: crate::ir::types::ExprId) -> Option<EnvVal<D>> {
        let ran = self.ran.get(&id)?;
        Some(match self.unresolved.contains(&id) {
            true => ran.join(&EnvVal::Val(D::top())),
            false => ran.clone(),
        })
    }
}

/// When a loop header stops joining and starts widening (ADR-014): after
/// `after` arrivals over a back edge, up to the tightest of `thresholds`.
#[derive(Debug, Clone, Copy)]
pub struct Widening<'a> {
    pub after: usize,
    pub thresholds: &'a [f64],
}

impl Widening<'static> {
    /// No thresholds harvested: a growing bound widens straight to ±∞ — the
    /// policy of a probe evaluated outside any component's fixpoint.
    pub const DEFAULT: Widening<'static> = Widening {
        after: 3,
        thresholds: &[],
    };
}

impl<'a, D: AbstractDomain> AnalysisCtx<'a, D> {
    /// Construct with `NullCtx` as the query context (tests, simple impls).
    pub fn null(
        component: ComponentId,
        state: &'a mut StateStore<D>,
        memo: &'a MemoStore<D>,
        heap: &'a mut Heap,
    ) -> Self {
        static NULL: NullCtx = NullCtx;
        AnalysisCtx {
            component,
            state,
            memo,
            start: None,
            heap,
            query: &NULL,
            inter: None,
            widening: Widening::DEFAULT,
            plans: None,
            calls: None,
            returns: Returns::default(),
            render: false,
            escaped: false,
            stmt: crate::engine::calls::StmtAt::of_component(component, None),
            path: Path::default(),
        }
    }

    /// Record into the call relation, when this context records one.
    pub fn record(&self, f: impl FnOnce(&mut crate::engine::CallRelation)) {
        if let Some(calls) = self.calls {
            f(&mut calls.borrow_mut());
        }
    }

    /// The allocation sites `expr` may denote ([`resolve_locs`]), a call read
    /// off what this pass recorded it returning ([`Returns`]).
    ///
    /// [`resolve_locs`]: crate::domains::stores::resolve_locs
    pub fn resolve_locs(
        &self,
        expr: &crate::ir::expr::Expr,
        env: &AbstractEnv<D>,
    ) -> Option<Sites> {
        let returned = |id| self.returns.get(id).and_then(|v| v.sites().cloned());
        crate::domains::stores::resolve_locs_with(expr, env, self.heap, &returned)
    }

    /// Weakly store `val`, pointing to `sites`, into slot `(owner, label)`:
    /// the component's own slot in its store and its heap (#471), another
    /// component's in the shared store its owner's fixpoint imports. Every
    /// slot write lands through here.
    pub fn write_slot(
        &mut self,
        owner: ComponentId,
        label: crate::ir::types::HookLabel,
        val: D,
        sites: Option<Sites>,
    ) {
        if owner == self.component {
            let held = EnvVal::located(sites, val.as_state_value().unwrap_or_else(StateValue::top));
            self.heap.hold_in_slot(owner.hook_site(label), &held);
            self.state.update(label, val);
        } else if let Some(inter) = self.inter
            && !inter.probe
        {
            let val = val.as_state_value().unwrap_or_else(StateValue::top);
            inter.shared_state.borrow_mut().update(owner, label, val);
        }
    }
}

// ── FixpointCtx ───────────────────────────────────────────────────────────────

/// What a component's fixpoint knows that a body cannot read off its own
/// syntax: the `useCallback` bodies and the `useReducer` reducers in reach,
/// the events the program dispatches itself, and the arguments of the
/// hooks it did not inline.
/// Fixed for the whole fixpoint — built once, borrowed by every pass.
pub struct FixpointCtx<'a> {
    /// `useCallback` body CFGs by hook label (see `QueryContext::callback_body`).
    pub callbacks: &'a std::collections::HashMap<
        crate::ir::types::HookLabel,
        std::sync::Arc<crate::ir::cfg::CFG>,
    >,
    /// The component's hooks, post-expansion (see `QueryContext::callback`).
    pub hooks: &'a [crate::ir::HookEntry],
    /// The component's hook calls (see `QueryContext::is_model_hook`).
    pub hook_provenance: &'a [crate::ir::hooks::HookProvenance],
    /// `useReducer` reducers reachable from this component (see
    /// `QueryContext::reducer`).
    pub reducers: &'a Reducers<'a>,
    /// See `QueryContext::dispatches`.
    pub(crate) dispatches: &'a crate::engine::listeners::Dispatches,
    /// See `QueryContext::hook_args`.
    pub hook_args:
        &'a std::collections::HashMap<crate::ir::types::HookLabel, Vec<crate::ir::expr::Expr>>,
    /// See `QueryContext::hands_back`.
    pub hands_back:
        &'a std::collections::HashMap<crate::ir::types::HookLabel, &'a crate::ir::expr::Expr>,
    /// See `QueryContext::hook_reads`.
    pub hook_reads:
        &'a std::collections::HashMap<crate::ir::types::HookLabel, Vec<crate::ir::expr::Expr>>,
    /// See `QueryContext::result_of`.
    pub results: &'a std::collections::HashMap<crate::ir::types::Var, crate::ir::types::ExprId>,
    /// See `QueryContext::module_binding`.
    pub module: &'a std::collections::HashMap<crate::ir::types::Var, Vec<crate::ir::types::ExprId>>,
    /// See `QueryContext::package_import`.
    pub packages: &'a std::collections::HashSet<crate::ir::types::Var>,
    /// See `QueryContext::packages_intact`.
    pub packages_intact: bool,
    /// See `QueryContext::package_props_run_on_events`.
    pub package_props_run_on_events: bool,
    /// See `QueryContext::package_props_run_on_user_events`.
    pub package_props_run_on_user_events: bool,
    /// The program's module scope, for `QueryContext::builtin_global`.
    pub modules: &'a crate::engine::ModuleScope,
    /// See `QueryContext::resolves_children`.
    pub resolves_children: bool,
    /// See `QueryContext::context_read`.
    pub context_reads: &'a std::collections::HashMap<
        crate::ir::types::HookLabel,
        &'a crate::engine::contexts::ContextCell,
    >,
    /// The module `const`s the component's names denote, splices included:
    /// what an element's name is (`QueryContext::provided_context`).
    pub consts: &'a std::collections::HashMap<crate::ir::types::Var, crate::ir::ModuleConstInit>,
    /// The cells of the program's closed contexts.
    pub cells: &'a crate::engine::contexts::ContextCells,
}

impl QueryContext for FixpointCtx<'_> {
    fn context_read(
        &self,
        label: crate::ir::types::HookLabel,
    ) -> Option<&crate::engine::contexts::ContextCell> {
        self.context_reads.get(&label).copied()
    }

    fn provided_context(
        &self,
        element: &str,
        origin: Option<&crate::ir::ElementOrigin>,
    ) -> Option<&crate::ir::ContextId> {
        use crate::ir::{ElementOrigin, ModuleConstInit};
        if matches!(
            origin,
            Some(ElementOrigin::Local(_) | ElementOrigin::Unseen)
        ) {
            return None;
        }
        let base = crate::engine::render_deps::provided_context_name(element);
        match self.consts.get(base) {
            Some(ModuleConstInit::Context(id))
                if self.cells.read_by_program(self.modules.contexts(), id) =>
            {
                Some(id)
            }
            _ => None,
        }
    }

    fn provide(
        &self,
        context: &crate::ir::ContextId,
        component: ComponentId,
        at: Option<crate::ir::SourceRange>,
        val: &EnvVal<StateValue>,
        heap: Heap,
    ) {
        self.cells.provide(context, component, at, val, heap);
    }

    fn callback_body(
        &self,
        label: crate::ir::types::HookLabel,
    ) -> Option<std::sync::Arc<crate::ir::cfg::CFG>> {
        self.callbacks.get(&label).cloned()
    }

    fn is_model_site(&self, component: ComponentId, site: crate::ir::types::ExprId) -> bool {
        self.hook_provenance
            .iter()
            .any(|p| p.internal && component.hook_site(p.label) == site)
    }

    fn callback(&self, label: crate::ir::types::HookLabel) -> Option<&crate::ir::HookEntry> {
        self.hooks
            .iter()
            .find(|h| matches!(h, crate::ir::HookEntry::Callback { label: l, .. } if *l == label))
    }

    fn reducer(&self, owner: ComponentId, label: crate::ir::types::HookLabel) -> Option<Reducer> {
        self.reducers.get(owner, label)
    }

    fn dispatches(&self, event: Option<&str>) -> bool {
        self.dispatches
            .reach(&crate::engine::listeners::Events::of_name(event))
    }

    fn hook_args(&self, label: crate::ir::types::HookLabel) -> &[crate::ir::expr::Expr] {
        self.hook_args.get(&label).map_or(&[], Vec::as_slice)
    }

    fn result_of(&self, var: &str) -> Option<crate::ir::types::ExprId> {
        self.results.get(var).copied()
    }

    fn hook_reads(&self, label: crate::ir::types::HookLabel) -> &[crate::ir::expr::Expr] {
        self.hook_reads.get(&label).map_or(&[], Vec::as_slice)
    }

    fn hands_back(&self, label: crate::ir::types::HookLabel) -> Option<&crate::ir::expr::Expr> {
        self.hands_back.get(&label).copied()
    }

    fn module_binding(&self, name: &str) -> &[crate::ir::types::ExprId] {
        self.module.get(name).map_or(&[], Vec::as_slice)
    }

    fn package_import(&self, name: &str) -> bool {
        self.packages.contains(name)
    }

    fn packages_intact(&self) -> bool {
        self.packages_intact
    }

    fn package_props_run_on_events(&self) -> bool {
        self.package_props_run_on_events
    }

    fn package_props_run_on_user_events(&self) -> bool {
        self.package_props_run_on_user_events
    }

    fn builtin_global(&self, name: &str) -> bool {
        self.modules.builtin_global(name)
    }

    fn resolves_children(&self) -> bool {
        self.resolves_children
    }
}
