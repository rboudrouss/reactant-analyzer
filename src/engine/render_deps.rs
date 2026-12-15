//! Render dependence: which render inputs each part of a component's output
//! may be computed from.
//!
//! A separate forward analysis over the converged component, not a field of
//! the value domain: dependence is a different fact from value (a fresh
//! `{ a: text }` still depends on `text`), and keeping it apart leaves every
//! existing value comparison untouched. The lattice is a finite set of
//! [`Source`]s per variable, joined by union, so the fixpoint is trivial.
//!
//! The result is summary-local: a component's props read as [`Source::Prop`],
//! whatever the parent passed. Composition across components happens over the
//! element sites ([`ElementSite`]), which is what lets a component analysed
//! only in phase 2 (props ⊤) keep a precise summary.
//!
//! What the summary separates:
//! - [`RenderDeps::genuine`]: the sources the component itself *uses*, meaning what
//!   reaches its host output (attributes, text, handler closures on host
//!   elements), its effects (deps lists and bodies), render-phase side
//!   effects (statement calls, member writes), the arguments of an opaque
//!   hook, and the conditions every returned value is built under;
//! - [`RenderDeps::sites`]: every component element the render builds, with
//!   the sources each prop may depend on. An element's props are *forwarded*,
//!   not used: the element value itself contributes nothing to `genuine`;
//! - [`RenderDeps::handlers`]: the event handler props of its host elements,
//!   with their sources: where a setter handed down lands.
//!
//! Over-approximation, in the direction the consumers need: a source missing
//! from `genuine` is proven unused by the component. A name of the file's
//! scope reads as [`Source::Module`], and a function value records the
//! module names it writes ([`Deps::writes`]), so a handler that writes a
//! module binding beside a state is followed to whatever reads that binding.
//! What stays unseen is a write hidden behind a call the analysis cannot see
//! into (an import, a utility in expression position: #51, #52).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use imbl::{OrdMap, ordmap::DiffItem};

use crate::domains::AbstractDomain;
use crate::engine::{
    AnalysisResult, HookKind,
    dominance::controlling_branches,
    purity::{self, Callee, Kind},
};
use crate::ir::{
    cfg::{CFG, Terminator},
    expr::{
        Accessor, ElementOrigin, Expr, MarkerVal, Prim, SPREAD_KEY_PREFIX, SummaryValue, UnaryOp,
        accessor_of, mutation_receiver,
    },
    free_vars::{collect_used_vars, compute_free_vars},
    hooks::HookEntry,
    module::{AccessKey, AccessorNames},
    source_range::SourceRange,
    stmt::{MemberKey, Stmt},
    types::{BlockId, HookLabel, Symbol, Var},
    {ContextId, ModuleConstInit},
};
use crate::lowering::hook_extractor::{is_native_event_prop, prop_to_event};
use crate::lowering::is_hook_name;

/// A render input a value may be computed from, in the frame of one component.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Source {
    /// The value of the component's own state slot (inlined custom hooks'
    /// slots included).
    Slot(HookLabel),
    /// The setter of one of its state slots: a *write capability*. It never
    /// changes, but whoever uses it has to sit below the slot's owner.
    Setter(HookLabel),
    /// One top-level prop.
    Prop(Symbol),
    /// The props object as a whole (`{...props}`, `props[k]`, `f(props)`).
    AllProps,
    /// A ref's contents.
    Ref(HookLabel),
    /// The result of a hook the engine does not model (an unresolved custom
    /// hook, a library hook, …): a reactive source outside the model.
    Hook(HookLabel),
    /// A proven React context: the context object itself, and what
    /// `useContext` reads from it. Its value comes from the nearest provider
    /// above, which the element tree pairs it with.
    Context(ContextId),
    /// A name the component does not bind (a module binding, an import, a
    /// global) that some function of the program writes: the one channel a
    /// handler can change besides state (`cache.x = …`, `counter++`,
    /// `seen.add(k)`), so a write to it travels with the write to the slot
    /// ([`Writes`]). A name nothing writes is not a render input and reads
    /// as nothing, which keeps the sets small. Frame-free: the same name in
    /// every component, which is what lets it be carried down the element
    /// tree untranslated.
    Module(Var),
    /// A held hook result, or a held member of a shaped one
    /// (`SummaryValue::Held`): a read of these cells of the store, which
    /// move only when a body writes them (ADR-046, #296, #539). Frame-free
    /// like `Module`; every reader but the trigger relation reads it as a
    /// source outside the model, as it reads `Hook`.
    Store(crate::ir::expr::StoreCells),
}

/// The module names a function value may write when called: an assignment,
/// a member write, or a mutating method (the ADR-028 list) whose root reads
/// as [`Source::Module`], nested closures included. `top`: a root the
/// analysis could not place, so the function may write anything.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Writes {
    pub top: bool,
    pub names: BTreeSet<Var>,
}

impl Writes {
    pub fn top() -> Self {
        Writes {
            top: true,
            names: BTreeSet::new(),
        }
    }

    pub fn union_with(&mut self, other: &Writes) {
        self.top |= other.top;
        if self.top {
            self.names.clear();
        } else {
            self.names.extend(other.names.iter().cloned());
        }
    }

    /// The sources a write to these names changes.
    pub fn sources(&self) -> impl Iterator<Item = Source> + '_ {
        self.names.iter().cloned().map(Source::Module)
    }
}

/// May-set of sources. `top` is "may depend on anything".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Deps {
    pub top: bool,
    pub set: BTreeSet<Source>,
    /// The part of `set` a function value reaches, when called, only behind
    /// a test of its own arguments (`e => { if (e.key === "Enter") f() }`
    /// has `f` here). A must-fact: one ungated contributor takes a source
    /// out.
    pub gated: BTreeSet<Source>,
    /// The part of `set` a function value only captures: named in its body,
    /// not read when the value is computed (`() => ref.current` holds the
    /// ref's contents here, unread until a call). A must-fact like `gated`.
    pub captured: BTreeSet<Source>,
    /// For a function value: what calling it writes besides state.
    pub writes: Writes,
    /// The value may be computed through a call not known to compute the
    /// same content from the same inputs ([`purity`]: `Math.random()`, an
    /// import), so it may move with none of its sources (#224); whether it
    /// does is also a question about the value
    /// ([`call_may_differ`](crate::engine::guards::call_may_differ)). Whether
    /// a known builtin's result is a new reference is the value's alone.
    pub impure: bool,
}

/// `mine ∪ theirs` restricted to the sources no contributor holds outside
/// its own tag: the join of two must-tags over `set`s.
fn join_must_tag(
    mine: &mut BTreeSet<Source>,
    my_set: &BTreeSet<Source>,
    theirs: &BTreeSet<Source>,
    their_set: &BTreeSet<Source>,
) {
    let untagged: BTreeSet<Source> = my_set
        .difference(mine)
        .chain(their_set.difference(theirs))
        .cloned()
        .collect();
    mine.extend(theirs.iter().cloned());
    mine.retain(|s| !untagged.contains(s));
}

impl Deps {
    pub fn one(s: Source) -> Self {
        Deps {
            set: BTreeSet::from([s]),
            ..Deps::default()
        }
    }

    pub fn top() -> Self {
        Deps {
            top: true,
            writes: Writes::top(),
            ..Deps::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        !self.top && self.set.is_empty()
    }

    pub fn union_with(&mut self, other: &Deps) {
        self.top |= other.top;
        self.impure |= other.impure;
        self.writes.union_with(&other.writes);
        if self.top {
            self.set.clear();
            self.gated.clear();
            self.captured.clear();
            return;
        }
        join_must_tag(&mut self.gated, &self.set, &other.gated, &other.set);
        join_must_tag(&mut self.captured, &self.set, &other.captured, &other.set);
        self.set.extend(other.set.iter().cloned());
    }

    /// The same sources, none of them gated or merely captured: the value is
    /// no longer the function those tags described — a call may have run it,
    /// reading what it captures. Its writes stay: a call may return a
    /// function that calls its arguments (`debounce(fn)`, a hook handed a
    /// callback), and a may-fact survives what a must-fact cannot.
    fn ungated(mut self) -> Self {
        self.gated.clear();
        self.captured.clear();
        self
    }

    /// `true` when a value with these deps may be affected by `rel`: they share
    /// a source, either side is ⊤, or one side depends on the whole props
    /// object while the other names a prop.
    pub fn touches(&self, rel: &Relevance) -> bool {
        (self.top && !rel.is_empty()) || self.set.iter().any(|s| source_touches(s, rel))
    }

    /// `true` when every source of `rel` these deps carry is gated: calling
    /// the value reaches `rel` only behind a test of the call's arguments.
    pub fn gated_for(&self, rel: &Relevance) -> bool {
        let mut hit = self
            .set
            .iter()
            .filter(|s| source_touches(s, rel))
            .peekable();
        !self.top && hit.peek().is_some() && hit.all(|s| self.gated.contains(s))
    }
}

fn source_touches(s: &Source, rel: &Relevance) -> bool {
    rel.sources.contains(s)
        || (rel.any_prop && matches!(s, Source::Prop(_) | Source::AllProps))
        || (*s == Source::AllProps && rel.sources.iter().any(|x| matches!(x, Source::Prop(_))))
}

/// The sources a question is about, in one component's frame.
#[derive(Debug, Clone, Default)]
pub struct Relevance {
    /// Every prop: the parent spread a relevant value into the element, so
    /// any prop may carry it.
    pub any_prop: bool,
    pub sources: BTreeSet<Source>,
}

impl Relevance {
    pub fn of(sources: impl IntoIterator<Item = Source>) -> Self {
        Relevance {
            any_prop: false,
            sources: sources.into_iter().collect(),
        }
    }

    pub fn any_prop() -> Self {
        Relevance {
            any_prop: true,
            sources: BTreeSet::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        !self.any_prop && self.sources.is_empty()
    }

    /// The contexts it names: a context reaches every element below its
    /// provider, whatever props they are handed.
    pub fn contexts(&self) -> impl Iterator<Item = &Source> {
        self.sources
            .iter()
            .filter(|s| matches!(s, Source::Context(_)))
    }

    /// The module names it names: frame-free, so they reach every component
    /// of the tree untranslated, whatever props it is handed.
    pub fn modules(&self) -> impl Iterator<Item = &Source> {
        self.sources
            .iter()
            .filter(|s| matches!(s, Source::Module(_)))
    }
}

/// A component element built by the render (`<Child a={x} />`).
#[derive(Debug, Clone)]
pub struct ElementSite {
    pub name: Symbol,
    pub origin: Option<Arc<ElementOrigin>>,
    pub span: Option<SourceRange>,
    /// Per explicit prop, what it may depend on (`children` included).
    pub props: Vec<(Symbol, Deps)>,
    /// What the spread entries (`{...rest}`) may depend on: any prop of the
    /// child may carry it.
    pub spread: Deps,
    /// The conditions the element is built under.
    pub guard: Deps,
    /// Built in a callback the render passes to a call (`.map`): possibly
    /// many instances, possibly none.
    pub in_list: bool,
    /// The element is the provider of a proven context (`<Ctx.Provider>`, or
    /// `<Ctx>` since React 19): its `value` reaches the context's consumers
    /// below, and its children render unchanged.
    pub provides: Option<ContextId>,
    /// Index (in [`RenderDeps::sites`]) of the element this one is nested in
    /// as a prop or child: `<Provider value={v}><Row /></Provider>` gives
    /// `Row` the provider's index. What reaches the enclosing element may
    /// reach this one through it (a context, a clone).
    pub parent: Option<usize>,
}

/// An event handler prop of a host element built by the render
/// (`<input onChange={f} />`): where a write capability the component was
/// handed ends up being called.
#[derive(Debug, Clone)]
pub struct HostHandler {
    /// The event, as `HookEntry::Handler` names it (`onChange` → `change`).
    /// `None` for a spread onto the element (`<input {...rest} />`), which
    /// may hand it any handler.
    pub event: Option<String>,
    pub tag: Symbol,
    /// The element's literal `type` attribute, lowercased.
    pub input_type: Option<String>,
    /// The prop's span, the one `HookEntry::Handler` records (the element's
    /// for a spread).
    pub span: Option<SourceRange>,
    /// For a spread: the event props the element also names, which are its
    /// own handlers, not the spread's.
    pub named: Vec<Symbol>,
    /// What the handler value may depend on.
    pub deps: Deps,
}

/// Render dependence summary of one component.
#[derive(Debug, Clone, Default)]
pub struct RenderDeps {
    pub genuine: Deps,
    pub sites: Vec<ElementSite>,
    pub handlers: Vec<HostHandler>,
    /// The component may read a context the analysis cannot name: a
    /// `useContext` of an unproven object or reached through an inlined hook,
    /// or a hook of user code the engine could not see into.
    pub any_context: bool,
    /// Per effect, the module names its body (callbacks it registers
    /// included) may write: what a write it makes to a slot travels with.
    pub effect_writes: BTreeMap<HookLabel, Writes>,
    /// Per effect or memo with a written deps list, what each element (in
    /// `elems` order) may be computed from, read where the hook is called:
    /// what the re-run class of a dep the value domain cannot label is read
    /// off (`engine::triggers`).
    pub effect_deps: BTreeMap<HookLabel, Vec<Deps>>,
}

impl RenderDeps {
    /// Whether the component uses `rel`: its own output, effects or hooks
    /// depend on it, or `rel` names a context it may read.
    pub fn uses(&self, rel: &Relevance) -> bool {
        self.genuine.touches(rel) || (self.any_context && rel.contexts().next().is_some())
    }
}

/// Iteration cap per CFG. The lattice is finite, so the cap is a guard, not a
/// precision knob: hitting it makes the summary ⊤, never smaller.
const MAX_ROUNDS: usize = 64;
/// Nesting cap for callbacks analysed inside callbacks (`.map` in `.map`).
const MAX_NESTING: usize = 8;

/// Abstract value: its sources, plus the object shape when the analysis knows
/// one (the props object, or a local object literal whose members keep their
/// own sources, which is what a destructured custom-hook return needs), and
/// what kind of value it is known to be, for the builtins a call through it
/// can name ([`purity`]).
#[derive(Debug, Clone, PartialEq)]
struct DVal {
    deps: Deps,
    shape: Shape,
    kind: Kind,
}

#[derive(Debug, Clone, PartialEq)]
enum Shape {
    None,
    Props,
    Members(Arc<BTreeMap<Symbol, DVal>>),
    /// An object literal with spreads: a member it names is that value and
    /// whatever a later spread may put there; a name it does not write is
    /// whatever a spread may put there.
    Spread {
        members: Arc<BTreeMap<Symbol, DVal>>,
        spreads: Arc<Vec<DVal>>,
    },
}

impl DVal {
    fn empty() -> Self {
        DVal::of(Deps::default())
    }
    fn of(deps: Deps) -> Self {
        DVal {
            deps,
            shape: Shape::None,
            kind: Kind::Unknown,
        }
    }
    fn of_kind(deps: Deps, kind: Kind) -> Self {
        DVal {
            kind,
            ..DVal::of(deps)
        }
    }
    fn join(&self, other: &DVal) -> DVal {
        let mut deps = self.deps.clone();
        deps.union_with(&other.deps);
        let shape = match (&self.shape, &other.shape) {
            (Shape::Props, Shape::Props) => Shape::Props,
            (Shape::Members(a), Shape::Members(b)) => {
                let mut m: BTreeMap<Symbol, DVal> = (**a).clone();
                for (k, v) in b.iter() {
                    let joined = match m.get(k) {
                        Some(x) => x.join(v),
                        None => v.clone(),
                    };
                    m.insert(k.clone(), joined);
                }
                Shape::Members(Arc::new(m))
            }
            _ => Shape::None,
        };
        DVal {
            deps,
            shape,
            kind: self.kind.join(other.kind),
        }
    }
}

/// One block's bindings: a persistent map, so the env of every block shares
/// with its predecessor's whatever the block did not rebind (ADR-045), and a
/// join walks only the names that differ.
type Env = OrdMap<Var, Arc<DVal>>;

/// Join `b` into `a`; `true` when `a` grew. A name bound to the same value
/// on both sides is left as it is: the join is idempotent.
fn join_env(a: &mut Env, b: &Env) -> bool {
    let grown: Vec<(Var, Arc<DVal>)> = a
        .diff(b)
        .filter_map(|item| match item {
            DiffItem::Update {
                old: (k, x),
                new: (_, v),
            } => {
                let j = x.join(v);
                (j != **x).then(|| (k.clone(), Arc::new(j)))
            }
            DiffItem::Add(k, v) => Some((k.clone(), v.clone())),
            DiffItem::Remove(..) => None,
        })
        .collect();
    let changed = !grown.is_empty();
    for (k, v) in grown {
        a.insert(k, v);
    }
    changed
}

/// The binding an element names when it provides a context: `Ctx` for
/// `<Ctx.Provider>` and, since React 19, for `<Ctx>`. The one definition of the
/// provider spelling, for the engine and the rules alike (#177); whether the
/// binding is a proven context is the caller's question.
pub fn provided_context_name(element: &str) -> &str {
    element.strip_suffix(".Provider").unwrap_or(element)
}

/// The names outside its bodies a component writes: the roots of the writes
/// in its render and in every hook body, nested closures included. The union
/// over the program is what [`render_deps`] reads a free name against.
pub fn written_names(result: &AnalysisResult<impl AbstractDomain>) -> HashSet<Var> {
    written_in(
        std::slice::from_ref(&result.param),
        &result.render_cfg,
        &result.hooks,
    )
}

/// [`written_names`] of a body with its parameters and its hook table, before
/// it is an [`AnalysisResult`]: a component or a custom hook as lowered.
pub(crate) fn written_in(params: &[Var], body: &CFG, hooks: &[HookEntry]) -> HashSet<Var> {
    let mut out = written_roots(params, body);
    // A callback's own parameter is bound in its body: a default it stores
    // there (`({ a } = {}) => …` assigns its `__p0`) writes nothing outside.
    for hook in hooks {
        if let Some(body) = hook.body_cfg() {
            out.extend(written_roots(hook.body_params(), body));
        }
    }
    out
}

/// Compute the summary of one converged component. `written`: the names
/// some function of the program writes ([`written_names`], joined over every
/// component), the only free names that read as [`Source::Module`].
pub fn render_deps(
    result: &AnalysisResult<impl AbstractDomain>,
    written: &HashSet<Var>,
) -> RenderDeps {
    let hooks: HashMap<HookLabel, &HookEntry> =
        result.hooks.iter().map(|h| (h.label(), h)).collect();
    let kinds: HashMap<HookLabel, HookKind> = result
        .hook_calls
        .iter()
        .map(|h| (h.label, h.kind))
        .collect();
    let inlined: HashSet<HookLabel> = result
        .hook_provenance
        .iter()
        .filter(|p| p.inlined)
        .map(|p| p.label)
        .collect();
    let seen: HashSet<HookLabel> = result
        .hook_calls
        .iter()
        .filter(|h| !h.opaque)
        .map(|h| h.label)
        .collect();
    let mut a = Analyzer {
        hooks: &hooks,
        kinds: &kinds,
        seen: &seen,
        consts: &result.module_consts,
        param: &result.param,
        module_written: written,
        out: RenderDeps::default(),
        top: false,
        free: Default::default(),
        gated: Default::default(),
        written: Default::default(),
        inline_hook: Default::default(),
        accessors: result.heap.defined(),
        identities: &result.identity_exports,
    };
    let mut entry = Env::new();
    entry.insert(
        result.param.clone(),
        Arc::new(DVal {
            shape: Shape::Props,
            ..DVal::of(Deps::one(Source::AllProps))
        }),
    );
    let top_frame = Collect {
        pc: Deps::default(),
        in_list: false,
        depth: 0,
        parent: None,
    };
    let run = a.run_cfg(&result.render_cfg, entry, &top_frame, true);

    // Effects run because the render ran: what their deps list and body read
    // is used by the component. Evaluated in the env of the block the hook is
    // called in (its exit env: a superset of what the call site can see).
    for call in &result.hook_calls {
        let Some(hook) = hooks.get(&call.label) else {
            continue;
        };
        let env = run.out_env.get(&call.block_id).cloned().unwrap_or_default();
        let pc = run.pc.get(&call.block_id).cloned().unwrap_or_default();
        let mut used = pc;
        match hook {
            HookEntry::Effect { body_cfg, deps, .. } => {
                for v in a.free_vars(body_cfg).iter() {
                    used.union_with(&a.var(&env, v).deps);
                }
                if let Some(l) = deps.list() {
                    let per_dep: Vec<Deps> = l.elems.iter().map(|e| a.eval(e, &env).deps).collect();
                    for d in &per_dep {
                        used.union_with(d);
                    }
                    a.out.effect_deps.insert(call.label, per_dep);
                }
                let writes = a.writes_of(&[], body_cfg, &env);
                a.out.effect_writes.insert(call.label, writes);
            }
            // Still present after expansion: the hook was not inlined, so
            // whatever it is handed may be used in any way.
            HookEntry::Custom { args, .. } => {
                for e in args {
                    used.union_with(&a.eval(e, &env).deps);
                }
                a.out.any_context |= a.reads_unnamed_context(hook, &env, &inlined);
            }
            // A memo's list gates its body as an effect's does (#249). What
            // the memo makes is used only where its value is, so its deps
            // are recorded for the re-run class and used by nothing here.
            HookEntry::Memo { deps, .. } => {
                if let Some(l) = deps.list() {
                    let per_dep: Vec<Deps> = l.elems.iter().map(|e| a.eval(e, &env).deps).collect();
                    a.out.effect_deps.insert(call.label, per_dep);
                }
                continue;
            }
            _ => continue,
        }
        a.out.genuine.union_with(&used);
    }
    if a.top {
        a.out.genuine = Deps::top();
        for d in a.out.effect_deps.values_mut().flatten() {
            *d = Deps::top();
        }
    }
    a.out.any_context |= a.inline_hook.get();
    a.out
}

struct Analyzer<'a> {
    hooks: &'a HashMap<HookLabel, &'a HookEntry>,
    kinds: &'a HashMap<HookLabel, HookKind>,
    /// The hook calls the analysis sees into: inlined, summarised, or a
    /// closed context's read (#28).
    seen: &'a HashSet<HookLabel>,
    consts: &'a HashMap<Var, ModuleConstInit>,
    param: &'a Var,
    /// The free names some function of the program writes.
    module_written: &'a HashSet<Var>,
    out: RenderDeps,
    /// Set when a cap was hit: the whole summary degrades to ⊤.
    top: bool,
    /// Free variables per body, by address: a body is evaluated once per
    /// fixpoint round, and bodies are shared (`Arc`) across splices.
    free: std::cell::RefCell<HashMap<usize, Arc<HashSet<Var>>>>,
    /// [`param_gated_vars`] per body, by address, for the same reason.
    gated: std::cell::RefCell<HashMap<usize, Arc<HashSet<Var>>>>,
    /// [`written_roots`] per body, by address, for the same reason.
    written: std::cell::RefCell<HashMap<usize, Arc<HashSet<Var>>>>,
    /// The render calls a hook where lowering records none
    /// (`<p>{useTheme()}</p>`): it may read any context.
    inline_hook: std::cell::Cell<bool>,
    /// The member names some accessor of the program defines (#334).
    accessors: &'a AccessorNames,
    /// The free names bound to a package's identity helper
    /// ([`AnalysisResult::identity_exports`]).
    identities: &'a HashSet<Var>,
}

struct Run {
    out_env: HashMap<BlockId, Env>,
    pc: HashMap<BlockId, Deps>,
}

/// Collection context of the final pass over a CFG.
#[derive(Clone)]
struct Collect {
    pc: Deps,
    in_list: bool,
    depth: usize,
    parent: Option<usize>,
}

impl<'a> Analyzer<'a> {
    fn free_vars(&self, body: &CFG) -> Arc<HashSet<Var>> {
        let key = body as *const CFG as usize;
        if let Some(f) = self.free.borrow().get(&key) {
            return f.clone();
        }
        let f = Arc::new(compute_free_vars(body));
        self.free.borrow_mut().insert(key, f.clone());
        f
    }

    /// A function value: what its body captures, all of it `captured`, with
    /// the captures it reaches only behind a test of `params` gated.
    fn closure(&self, params: &[Var], body: &CFG, env: &Env) -> Deps {
        let key = body as *const CFG as usize;
        let cached = self.gated.borrow().get(&key).cloned();
        let behind = cached.unwrap_or_else(|| {
            let g = Arc::new(param_gated_vars(params, body));
            self.gated.borrow_mut().insert(key, g.clone());
            g
        });
        let mut d = Deps::default();
        for v in self.free_vars(body).iter() {
            if params.contains(v) {
                continue;
            }
            let mut c = self.var(env, v).deps;
            if behind.contains(v) {
                c.gated = c.set.clone();
            }
            d.union_with(&c);
        }
        d.captured = d.set.clone();
        d.writes.union_with(&self.writes_of(params, body, env));
        d
    }

    /// The module names `body` may write when run: the module sources of
    /// the values its written roots may alias (`const c = cache; c.x = 1`
    /// writes `cache`). A root whose value is ⊤ may be anything.
    fn writes_of(&self, params: &[Var], body: &CFG, env: &Env) -> Writes {
        let key = body as *const CFG as usize;
        let cached = self.written.borrow().get(&key).cloned();
        let roots = cached.unwrap_or_else(|| {
            let r = Arc::new(written_roots(params, body));
            self.written.borrow_mut().insert(key, r.clone());
            r
        });
        let mut w = Writes::default();
        for r in roots.iter() {
            let d = self.var(env, r).deps;
            if d.top {
                w = Writes::top();
                break;
            }
            w.names.extend(d.set.iter().filter_map(|s| match s {
                Source::Module(m) => Some(m.clone()),
                _ => None,
            }));
        }
        w
    }

    fn var(&self, env: &Env, v: &Var) -> DVal {
        if v == self.param {
            return env.get(v).map(|d| (**d).clone()).unwrap_or(DVal {
                shape: Shape::Props,
                ..DVal::of(Deps::one(Source::AllProps))
            });
        }
        // Not bound here: module scope, an import or a global. A proven
        // context object reads as its context, whose value its provider
        // sets; a name some function writes as the name itself; anything
        // else is constant across renders and reads as nothing, and may be
        // a global the builtin table knows.
        env.get(v)
            .map(|d| (**d).clone())
            .unwrap_or_else(|| match self.consts.get(v) {
                Some(ModuleConstInit::Context(id)) => {
                    DVal::of(Deps::one(Source::Context(id.clone())))
                }
                _ if self.module_written.contains(v) => {
                    DVal::of(Deps::one(Source::Module(v.clone())))
                }
                Some(_) => DVal::empty(),
                None => DVal::of_kind(Deps::default(), purity::global(v)),
            })
    }

    /// [`Self::var`]'s kind alone.
    fn var_kind(&self, env: &Env, v: &str) -> Kind {
        match env.get(v) {
            Some(d) => d.kind,
            None if v == self.param.as_str()
                || self.consts.contains_key(v)
                || self.module_written.contains(v) =>
            {
                Kind::Unknown
            }
            None => purity::global(v),
        }
    }

    /// The proven context a name denotes here (not shadowed by a local).
    fn context_of(&self, name: &str, env: &Env) -> Option<ContextId> {
        if env.contains_key(name) {
            return None;
        }
        match self.consts.get(name) {
            Some(ModuleConstInit::Context(id)) => Some(id.clone()),
            _ => None,
        }
    }

    /// Whether an opaque hook call may read a context [`Source::Context`]
    /// does not name. `useContext(C)` (or `use(C)`) written in the component
    /// with a proven `C` is named by its argument. Inlined from a custom hook,
    /// the argument is a name of the hook's file, which this file's constants
    /// cannot prove. Any other hook of user code may call `useContext`
    /// itself; a package hook cannot reach a context of the user's modules
    /// unless handed it, which its arguments show.
    fn reads_unnamed_context(
        &self,
        hook: &HookEntry,
        env: &Env,
        inlined: &HashSet<HookLabel>,
    ) -> bool {
        let HookEntry::Custom {
            label,
            name,
            args,
            import_source,
            resolved_file,
            ..
        } = hook
        else {
            return false;
        };
        if name == "useContext" || name == "use" {
            let proven = match args.first().map(Expr::peel_ts) {
                Some(Expr::Var(v)) => self.context_of(v, env).is_some(),
                _ => false,
            };
            return inlined.contains(label) || !proven;
        }
        resolved_file.is_some() || import_source.is_none()
    }

    /// Forward fixpoint over `cfg`, then (when `root`) the collection pass that
    /// records sites and genuine uses. `outer` is the context the CFG itself
    /// runs under: the conditions of the block that built the callback, and
    /// whether it is a list's body.
    fn run_cfg(&mut self, cfg: &CFG, entry: Env, outer: &Collect, root: bool) -> Run {
        let controllers = controlling_branches(cfg);
        let mut in_env: HashMap<BlockId, Env> = HashMap::from([(cfg.entry, entry)]);
        let mut out_env: HashMap<BlockId, Env> = HashMap::new();
        let mut pc: HashMap<BlockId, Deps> = HashMap::new();
        let order = cfg.rpo();
        let succs = cfg.successor_map();
        // Worklist in RPO priority: a block is revisited only when its input
        // env or one of its controlling conditions changed. A sweep of every
        // block per round re-cloned and re-compared each block's whole env
        // just to confirm nothing moved, which a large render body (many
        // spliced hooks: many blocks, many names) cannot afford.
        let pos: HashMap<BlockId, usize> = order.iter().enumerate().map(|(i, b)| (*b, i)).collect();
        let mut controls: HashMap<BlockId, Vec<usize>> = HashMap::new();
        for (b, brs) in &controllers {
            if let Some(&i) = pos.get(b) {
                for br in brs {
                    controls.entry(*br).or_default().push(i);
                }
            }
        }
        let mut dirty: BTreeSet<usize> = (0..order.len()).collect();
        // The same budget as `MAX_ROUNDS` sweeps of every block.
        let mut budget = MAX_ROUNDS * order.len();
        while let Some(i) = dirty.pop_first() {
            if budget == 0 {
                // Fail closed: the summary degrades to ⊤.
                self.top = true;
                break;
            }
            budget -= 1;
            let b = order[i];
            let Some(block) = cfg.blocks.get(&b) else {
                continue;
            };
            let mut p = outer.pc.clone();
            for br in controllers.get(&b).into_iter().flatten() {
                if let (Some(env), Some(Terminator::Branch { cond, .. })) =
                    (out_env.get(br), cfg.blocks.get(br).map(|x| &x.term))
                {
                    p.union_with(&self.eval(cond, env).deps);
                }
            }
            let mut env = in_env.get(&b).cloned().unwrap_or_default();
            for stmt in &block.stmts {
                self.transfer(stmt, &mut env, &p);
            }
            pc.insert(b, p);
            for &s in succs.get(&b).into_iter().flatten() {
                let slot = in_env.entry(s).or_default();
                if join_env(slot, &env)
                    && let Some(&j) = pos.get(&s)
                {
                    dirty.insert(j);
                }
            }
            if out_env.get(&b) != Some(&env) {
                out_env.insert(b, env);
                dirty.extend(controls.get(&b).into_iter().flatten().copied());
            }
        }
        // Collection pass: sites, and what the CFG uses.
        for &b in &order {
            let Some(block) = cfg.blocks.get(&b) else {
                continue;
            };
            let p = pc.get(&b).cloned().unwrap_or_default();
            let ctx = Collect {
                pc: p.clone(),
                ..outer.clone()
            };
            let mut env = in_env.get(&b).cloned().unwrap_or_default();
            for stmt in &block.stmts {
                match stmt {
                    Stmt::Let { rhs, .. } | Stmt::Assign { rhs, .. } => {
                        self.collect(rhs, &env, &ctx);
                    }
                    Stmt::ExprStmt(e, _) => {
                        self.collect(e, &env, &ctx);
                        if root && !destructures(e) {
                            let mut used = self.eval(e, &env).deps;
                            used.union_with(&p);
                            self.out.genuine.union_with(&used);
                        }
                    }
                    Stmt::MemberWrite { obj, key, rhs, .. } => {
                        self.collect(rhs, &env, &ctx);
                        if root {
                            let mut used = self.eval(obj, &env).deps;
                            used.union_with(&self.eval(rhs, &env).deps);
                            if let MemberKey::Index(i) = key {
                                used.union_with(&self.eval(i, &env).deps);
                            }
                            used.union_with(&p);
                            self.out.genuine.union_with(&used);
                        }
                    }
                }
                self.transfer(stmt, &mut env, &p);
            }
            match &block.term {
                Terminator::Return(e, _) => {
                    self.collect(e, &env, &ctx);
                    if root {
                        let mut used = self.eval(e, &env).deps;
                        used.union_with(&p);
                        self.out.genuine.union_with(&used);
                    }
                }
                Terminator::Branch { cond, .. } => self.collect(cond, &env, &ctx),
                _ => {}
            }
        }
        Run { out_env, pc }
    }

    fn transfer(&self, stmt: &Stmt, env: &mut Env, pc: &Deps) {
        match stmt {
            Stmt::Let { var, rhs, .. } | Stmt::Assign { var, rhs, .. } => {
                let mut v = self.eval(rhs, env);
                v.deps.union_with(pc);
                env.insert(var.clone(), Arc::new(v));
            }
            // A write through a member: the root binding may now hold the
            // written value (weak update), and loses any shape it had.
            Stmt::MemberWrite { obj, key, rhs, .. } => {
                if let Some(root) = root_var(obj) {
                    let mut d = self.var(env, &root).deps;
                    d.union_with(&self.eval(rhs, env).deps);
                    if let MemberKey::Index(i) = key {
                        d.union_with(&self.eval(i, env).deps);
                    }
                    d.union_with(pc);
                    env.insert(root, Arc::new(DVal::of(d)));
                }
            }
            // `xs.push(v)`: a method call may store its arguments in the
            // receiver.
            Stmt::ExprStmt(Expr::Call { fn_, args, .. }, _) => {
                if let Expr::FieldAccess { obj, .. } = fn_.peel_ts()
                    && let Some(root) = root_var(obj)
                    && !args.is_empty()
                {
                    let mut d = self.var(env, &root).deps;
                    for a in args {
                        d.union_with(&self.eval(a, env).deps);
                    }
                    env.insert(root, Arc::new(DVal::of(d)));
                }
            }
            Stmt::ExprStmt(..) => {}
        }
    }

    /// The member `field` of a value.
    fn member(&self, base: &DVal, field: &str) -> DVal {
        match &base.shape {
            Shape::Props => self.read(
                base,
                Deps::one(Source::Prop(field.to_string())),
                AccessKey::Named(field),
            ),
            Shape::Members(m) => match m.get(field) {
                Some(v) => v.clone(),
                None => self.computed(base, AccessKey::Named(field)),
            },
            Shape::Spread { members, spreads } => match members.get(field) {
                Some(v) => v.clone(),
                None => spreads
                    .iter()
                    .map(|s| self.member(s, field))
                    .reduce(|a, b| a.join(&b))
                    .unwrap_or_else(|| self.computed(base, AccessKey::Named(field))),
            },
            Shape::None => self.computed(base, AccessKey::Named(field)),
        }
    }

    /// A member of `base` no entry of it says (`key`), computed from it.
    fn computed(&self, base: &DVal, key: AccessKey<'_>) -> DVal {
        self.read(base, base.deps.clone(), key)
    }

    /// A read of `key` off `base`, of what `deps` says. A value of no known
    /// kind may run an accessor of the program there (#334), and a plain
    /// object React builds — the props object, a ref — one its chain may
    /// hold (#336): a call not known pure.
    fn read(&self, base: &DVal, deps: Deps, key: AccessKey<'_>) -> DVal {
        let runs = match (&base.shape, base.kind) {
            (Shape::Props, _) | (_, Kind::Plain) => self.accessors.may_run_off_plain(key),
            (_, kind) => kind == Kind::Unknown && self.accessors.may_run(key),
        };
        match runs {
            true => DVal::of(Deps {
                impure: true,
                ..deps.ungated()
            }),
            false => DVal::of(deps),
        }
    }

    fn eval(&self, e: &Expr, env: &Env) -> DVal {
        match e {
            Expr::Lit(p) => DVal::of_kind(Deps::default(), purity::lit(p)),
            Expr::SummaryVal(_) => DVal::empty(),
            Expr::Var(v) => self.var(env, v),
            Expr::StateVal(l) => DVal::of(Deps::one(Source::Slot(*l))),
            Expr::StateSetter(l) => DVal::of(Deps::one(Source::Setter(*l))),
            Expr::HookMarker(l, marker) => match self.kinds.get(l) {
                Some(HookKind::Ref) => DVal::of_kind(Deps::one(Source::Ref(*l)), Kind::Plain),
                // An opaque hook's result may be computed from its arguments,
                // like any call's (`useContext(Ctx)` reads `Ctx`'s value).
                Some(HookKind::Custom) | None => {
                    let held = match marker {
                        MarkerVal::Summary(SummaryValue::Held(cells)) => Some(*cells),
                        _ => None,
                    };
                    // A closed context's read is its value, which its
                    // argument names (#28): no result of code unseen.
                    let read = matches!(marker, MarkerVal::Unknown) && self.seen.contains(l);
                    let mut args = Deps::default();
                    let mut kind = Kind::Unknown;
                    if let Some(HookEntry::Custom {
                        args: values,
                        name,
                        import_source,
                        ..
                    }) = self.hooks.get(l)
                    {
                        for a in values {
                            args.union_with(&self.eval(a, env).deps.ungated());
                        }
                        kind = purity::hook_result(import_source.as_deref(), name);
                    }
                    // A held value reads the store, and moves with the
                    // hook's arguments too (ADR-046): with what a function
                    // argument reads, which the hook may call as it renders
                    // (SWR's key getter), and at every render when one is
                    // computed through an unknown call.
                    let store = |cells| {
                        let mut d = Deps::one(Source::Store(cells));
                        let mut a = args.clone();
                        a.captured.clear();
                        d.union_with(&a);
                        d
                    };
                    if let Some(cells) = held {
                        return DVal::of_kind(store(cells), kind);
                    }
                    let mut d = match read {
                        true => Deps::default(),
                        false => Deps::one(Source::Hook(*l)),
                    };
                    d.union_with(&args);
                    // The result moves through its own `Source::Hook` (#294);
                    // an argument computed through an unknown call adds
                    // nothing to that, and nothing to a function that only
                    // captures the result (#161).
                    d.impure = false;
                    // A shaped result's held members are read where the dep
                    // names them, as a whole held result is (#296); a member
                    // promised the same at every render is computed from
                    // nothing, as a setter is.
                    let members: BTreeMap<Symbol, DVal> = match marker {
                        MarkerVal::Summary(SummaryValue::Shape { members, .. }) => members
                            .iter()
                            .filter_map(|(k, v)| match v {
                                SummaryValue::Held(cells) => {
                                    Some((k.clone(), DVal::of(store(*cells))))
                                }
                                SummaryValue::StableRef
                                | SummaryValue::StoreWriter { stable: true, .. }
                                | SummaryValue::Wrapper { stable: true } => {
                                    Some((k.clone(), DVal::empty()))
                                }
                                _ => None,
                            })
                            .collect(),
                        _ => BTreeMap::new(),
                    };
                    DVal {
                        shape: match members.is_empty() {
                            true => Shape::None,
                            false => Shape::Members(Arc::new(members)),
                        },
                        ..DVal::of_kind(d, kind)
                    }
                }
                _ => DVal::empty(),
            },
            // A memoised value or callback is computed from what its body
            // reads and what its deps list names. A memo's body runs in the
            // render, so what it names is read (a function it names may be
            // called); a callback's body only captures, and a readable deps
            // list is what its identity changes with.
            Expr::MemoVal(l) | Expr::CallbackVal(l) => {
                let mut d = Deps::default();
                match self.hooks.get(l) {
                    Some(HookEntry::Memo { body_cfg, deps, .. }) => {
                        for v in self.free_vars(body_cfg).iter() {
                            let mut read = self.var(env, v).deps;
                            read.captured.clear();
                            d.union_with(&read);
                        }
                        for e in deps.list().map(|l| l.elems.as_slice()).unwrap_or(&[]) {
                            d.union_with(&self.eval(e, env).deps);
                        }
                    }
                    Some(HookEntry::Callback {
                        body_cfg,
                        deps,
                        params,
                        ..
                    }) => {
                        d = self.closure(params, body_cfg, env);
                        match deps.list() {
                            Some(list) => {
                                for e in &list.elems {
                                    d.union_with(&self.eval(e, env).deps);
                                }
                            }
                            None => d.captured.clear(),
                        }
                    }
                    _ => d = Deps::top(),
                }
                DVal::of(d)
            }
            Expr::FnLit {
                params, body_cfg, ..
            } => DVal::of(self.closure(params, body_cfg, env)),
            Expr::FieldAccess { obj, field } => self.member(&self.eval(obj, env), field),
            Expr::IndexAccess { arr, idx } => {
                let (a, i) = (self.eval(arr, env), self.eval(idx, env));
                let kind = purity::element(a.kind, idx);
                let constant = purity::constant_key(idx);
                // A position a shaped value names, as a member is
                // (`const [sp] = useSearchParams()`, #296).
                if let (Shape::Members(m), Some(k)) = (&a.shape, constant.as_deref())
                    && let Some(v) = m.get(k)
                {
                    return DVal { kind, ..v.clone() };
                }
                let key = purity::access(a.kind, constant.as_deref(), i.kind);
                let mut d = self.computed(&a, key).deps;
                d.union_with(&i.deps);
                DVal::of_kind(d, kind)
            }
            Expr::BinOp { op, lhs, rhs } => {
                let (l, r) = (self.eval(lhs, env), self.eval(rhs, env));
                let mut d = l.deps;
                d.union_with(&r.deps);
                DVal::of_kind(d, purity::binop(op, l.kind, r.kind))
            }
            Expr::UnaryOp { op, arg } => DVal::of_kind(self.eval(arg, env).deps, purity::unary(op)),
            Expr::TSAnnotated(arg) => {
                let v = self.eval(arg, env);
                DVal::of_kind(v.deps, v.kind)
            }
            // Entries of its operand, of no known kind.
            Expr::Spread(arg) => DVal::of(self.eval(arg, env).deps),
            // A package's identity helper (`queryOptions(o)`) is its
            // argument (#296).
            Expr::Call { fn_, args, .. }
                if matches!(fn_.peel_ts(), Expr::Var(v)
                    if self.identities.contains(v) && !env.contains_key(v))
                    && args.len() == 1
                    && !matches!(args[0].peel_ts(), Expr::Spread(_)) =>
            {
                self.eval(&args[0], env)
            }
            Expr::Call { fn_, args, .. } | Expr::New { fn_, args, .. } => {
                let name = match fn_.peel_ts() {
                    Expr::Var(v) => Some(v.as_str()),
                    Expr::FieldAccess { field, .. } => Some(field.as_str()),
                    _ => None,
                };
                if name.is_some_and(|n| n == "use" || is_hook_name(n)) {
                    self.inline_hook.set(true);
                }
                let (f, callee) = match fn_.peel_ts() {
                    Expr::FieldAccess { obj, field } => {
                        let recv = self.eval(obj, env);
                        let kind = recv.kind;
                        (self.member(&recv, field), Callee::Method(kind, field))
                    }
                    other => {
                        let f = self.eval(other, env);
                        let kind = f.kind;
                        (f, Callee::Value(kind))
                    }
                };
                let mut d = f.deps.ungated();
                let vals: Vec<DVal> = args.iter().map(|a| self.eval(a, env)).collect();
                for v in &vals {
                    d.union_with(&v.deps.clone().ungated());
                }
                // The result holds while its inputs do only through a callee
                // known to be a function of them (#224).
                let known = purity::call(
                    callee,
                    matches!(e, Expr::New { .. }),
                    args,
                    &|i| vals[i].kind,
                    &|v| self.var_kind(env, v),
                    self.accessors,
                );
                d.impure |= known.is_none();
                DVal::of_kind(d, known.unwrap_or_default())
            }
            Expr::ObjectLit { fields, .. } => {
                let mut d = Deps::default();
                let mut members: BTreeMap<Symbol, DVal> = BTreeMap::new();
                let mut spreads: Vec<DVal> = Vec::new();
                for (k, v) in fields {
                    let val = self.eval(v, env);
                    d.union_with(&val.deps);
                    if k.starts_with(SPREAD_KEY_PREFIX) {
                        // What it may put over every member written so far.
                        for (name, m) in members.iter_mut() {
                            *m = m.join(&self.member(&val, name));
                        }
                        spreads.push(val);
                    } else if let Some((half, name)) = accessor_of(k) {
                        // A read of the member a getter defines is a call of
                        // it (#321): what its body reads, through a call not
                        // known pure. A setter defines no value to read.
                        if half != Accessor::Get {
                            continue;
                        }
                        let call = DVal::of(Deps {
                            impure: true,
                            ..val.deps.ungated()
                        });
                        match name {
                            Some(name) => {
                                members.insert(name.to_string(), call);
                            }
                            None => {
                                for m in members.values_mut() {
                                    *m = m.join(&call);
                                }
                                spreads.push(call);
                            }
                        }
                    } else {
                        members.insert(k.clone(), val);
                    }
                }
                let members = Arc::new(members);
                DVal {
                    shape: if spreads.is_empty() {
                        Shape::Members(members)
                    } else {
                        Shape::Spread {
                            members,
                            spreads: Arc::new(spreads),
                        }
                    },
                    ..DVal::of(d)
                }
            }
            Expr::ArrayLit { elems, .. } => {
                let mut d = Deps::default();
                for x in elems {
                    d.union_with(&self.eval(x, env).deps);
                }
                DVal::of_kind(d, Kind::Array)
            }
            // The arguments of a call of the body (#324): what a caller
            // computed them from, which this body does not see.
            Expr::Arguments { .. } => DVal::of_kind(Deps::top(), Kind::Array),
            // The element's props are the child's inputs, attributed to the
            // site: the element value itself is not a use.
            Expr::CompApp { .. } => DVal::empty(),
            Expr::NativeElem {
                props, children, ..
            } => {
                let mut d = self.eval(props, env).deps;
                for c in children {
                    d.union_with(&self.eval(c, env).deps);
                }
                DVal::of(d)
            }
        }
    }

    /// Record the element sites `e` builds, descending into the callbacks it
    /// passes to calls (`.map`) and into the memo bodies it reads (both run
    /// during this render).
    fn collect(&mut self, e: &Expr, env: &Env, ctx: &Collect) {
        match e {
            Expr::CompApp {
                name,
                props,
                span,
                origin,
                ..
            } => {
                // The element type can be a value of this render (`const {
                // Modal } = useModal()`, `<Modal />`): what it depends on
                // decides which component mounts, like a condition does.
                let mut guard = ctx.pc.clone();
                let root = name.split('.').next().unwrap_or(name);
                if let Some(ty) = env.get(root) {
                    guard.union_with(&ty.deps);
                }
                let mut site = ElementSite {
                    name: name.clone(),
                    origin: origin.clone(),
                    span: *span,
                    props: Vec::new(),
                    spread: Deps::default(),
                    guard,
                    in_list: ctx.in_list,
                    provides: self.context_of(provided_context_name(name), env),
                    parent: ctx.parent,
                };
                match props.peel_ts() {
                    Expr::ObjectLit { fields, .. } => {
                        for (k, v) in fields {
                            let d = self.eval(v, env).deps;
                            if k.starts_with(SPREAD_KEY_PREFIX) {
                                site.spread.union_with(&d);
                            } else {
                                site.props.push((k.clone(), d));
                            }
                        }
                    }
                    other => site.spread = self.eval(other, env).deps,
                }
                self.out.sites.push(site);
                let inner = Collect {
                    parent: Some(self.out.sites.len() - 1),
                    ..ctx.clone()
                };
                self.collect(props, env, &inner);
            }
            Expr::Call { fn_, args, .. } | Expr::New { fn_, args, .. } => {
                self.collect(fn_, env, ctx);
                // The callback's parameters come from the receiver and the
                // other arguments (a synchronous higher-order call).
                let mut feed = match fn_.peel_ts() {
                    Expr::FieldAccess { obj, .. } => self.eval(obj, env).deps,
                    _ => Deps::default(),
                };
                for a in args {
                    if !matches!(a, Expr::FnLit { .. }) {
                        feed.union_with(&self.eval(a, env).deps);
                    }
                }
                for a in args {
                    match a {
                        Expr::FnLit {
                            params, body_cfg, ..
                        } => self.nested(body_cfg, params, &feed, env, ctx, true),
                        other => self.collect(other, env, ctx),
                    }
                }
            }
            Expr::MemoVal(l) => {
                let hooks = self.hooks;
                if let Some(HookEntry::Memo { body_cfg, .. }) = hooks.get(l) {
                    self.nested(body_cfg, &[], &Deps::default(), env, ctx, false);
                }
            }
            Expr::FnLit { .. } => {}
            // A host element is output of the component that builds it,
            // wherever it travels next (`<Modal><input value={text} /></Modal>`
            // hands the input to Modal, but only this render can refresh it).
            Expr::NativeElem {
                tag,
                props,
                prop_spans,
                span,
                ..
            } => {
                let mut used = self.eval(e, env).deps;
                used.union_with(&ctx.pc);
                self.out.genuine.union_with(&used);
                if let Expr::ObjectLit { fields, .. } = props.peel_ts() {
                    let input_type = fields.iter().find(|(k, _)| k == "type").and_then(|(_, v)| {
                        match v.peel_ts() {
                            Expr::Lit(Prim::String(s)) => Some(s.to_ascii_lowercase()),
                            _ => None,
                        }
                    });
                    let named: Vec<Symbol> = fields
                        .iter()
                        .filter(|(k, _)| is_native_event_prop(k))
                        .map(|(k, _)| k.clone())
                        .collect();
                    for (k, v) in fields {
                        let (event, at, named) = if k.starts_with(SPREAD_KEY_PREFIX) {
                            (None, *span, named.clone())
                        } else if is_native_event_prop(k) {
                            let at = prop_spans.iter().find(|(p, _)| p == k);
                            (Some(prop_to_event(k)), at.and_then(|(_, s)| *s), Vec::new())
                        } else {
                            continue;
                        };
                        self.out.handlers.push(HostHandler {
                            event,
                            tag: tag.clone(),
                            input_type: input_type.clone(),
                            span: at,
                            named,
                            deps: self.eval(v, env).deps,
                        });
                    }
                }
                e.for_each_child(&mut |c| self.collect(c, env, ctx));
            }
            _ => e.for_each_child(&mut |c| self.collect(c, env, ctx)),
        }
    }

    fn nested(
        &mut self,
        body: &CFG,
        params: &[Var],
        feed: &Deps,
        env: &Env,
        ctx: &Collect,
        list: bool,
    ) {
        if ctx.depth >= MAX_NESTING {
            self.top = true;
            return;
        }
        // Only what the body reads from outside (transitively, nested
        // closures included): copying the whole outer env into every block of
        // every callback is what a large render body cannot afford.
        let mut inner: Env = self
            .free_vars(body)
            .iter()
            .filter_map(|v| env.get(v).map(|d| (v.clone(), d.clone())))
            .collect();
        for p in params {
            inner.insert(p.clone(), Arc::new(DVal::of(feed.clone())));
        }
        let frame = Collect {
            in_list: ctx.in_list || list,
            depth: ctx.depth + 1,
            ..ctx.clone()
        };
        self.run_cfg(body, inner, &frame, false);
    }
}

fn root_var(e: &Expr) -> Option<Var> {
    e.root_var().cloned()
}

/// The names outside a function body its writes are rooted at: an assignment
/// to a name the body does not bind, a member write or a mutating method
/// ([`mutation_receiver`], the ADR-028 list) on something rooted at one. A
/// nested closure runs as a consequence of the body, so its roots count, minus
/// what the body binds.
pub(crate) fn written_roots(params: &[Var], body: &CFG) -> HashSet<Var> {
    fn exprs(e: &Expr, roots: &mut HashSet<Var>) {
        if let Some(r) = mutation_receiver(e).and_then(root_var) {
            roots.insert(r);
        }
        if let Expr::FnLit {
            params, body_cfg, ..
        } = e
        {
            roots.extend(written_roots(params, body_cfg));
            return;
        }
        e.for_each_child(&mut |c| exprs(c, roots));
    }
    let mut bound: HashSet<&Var> = params.iter().collect();
    let mut roots = HashSet::new();
    for stmt in body.blocks.values().flat_map(|b| &b.stmts) {
        match stmt {
            Stmt::Let { var, .. } => {
                bound.insert(var);
            }
            Stmt::Assign { var, .. } => {
                roots.insert(var.clone());
            }
            Stmt::MemberWrite { obj, .. } => roots.extend(root_var(obj)),
            Stmt::ExprStmt(..) => {}
        }
    }
    body.for_each_expr(&mut |e| exprs(e, &mut roots));
    roots.retain(|r| !bound.contains(r));
    roots
}

/// The iteration of an array pattern's source (#530), which is used where the
/// names the pattern binds are. A `for…of` uses what it iterates: its body
/// runs as many times as that has entries.
fn destructures(e: &Expr) -> bool {
    let Expr::UnaryOp {
        op: UnaryOp::Iterate,
        arg,
    } = e
    else {
        return false;
    };
    !matches!(arg.as_ref(), Expr::Var(v) if v.starts_with(crate::ir::names::ITERATED))
}

/// The free variables a function body reaches only behind a test of its own
/// parameters: `e => { if (e.key !== "Enter") return; submit(v) }` gives
/// `submit`. A use in a nested closure counts where the closure is built.
pub(crate) fn param_gated_vars(params: &[Var], body: &CFG) -> HashSet<Var> {
    let controllers = controlling_branches(body);
    let uses = |e: &Expr, tainted: &HashSet<Var>| {
        let mut u = HashSet::new();
        collect_used_vars(e, &mut u);
        u.iter().any(|v| tainted.contains(v))
    };
    // What the parameters flow into, and the blocks a test of them controls.
    let mut tainted: HashSet<Var> = params.iter().cloned().collect();
    let behind = |b: &BlockId, tainted: &HashSet<Var>| {
        controllers.get(b).into_iter().flatten().any(|br| {
            matches!(body.blocks.get(br).map(|x| &x.term),
                Some(Terminator::Branch { cond, .. }) if uses(cond, tainted))
        })
    };
    loop {
        let before = tainted.len();
        for (b, block) in &body.blocks {
            let under = behind(b, &tainted);
            for stmt in &block.stmts {
                if let Stmt::Let { var, rhs, .. } | Stmt::Assign { var, rhs, .. } = stmt
                    && (under || uses(rhs, &tainted))
                {
                    tainted.insert(var.clone());
                }
            }
        }
        if tainted.len() == before {
            break;
        }
    }
    let mut gated = HashSet::new();
    let mut open = HashSet::new();
    for (b, block) in &body.blocks {
        let out = if behind(b, &tainted) {
            &mut gated
        } else {
            &mut open
        };
        block.for_each_expr(&mut |e| collect_used_vars(e, out));
    }
    let free = compute_free_vars(body);
    gated
        .into_iter()
        .filter(|v| !open.contains(v) && free.contains(v) && !params.contains(v))
        .collect()
}
