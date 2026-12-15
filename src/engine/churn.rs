//! The program churn graph (ADR-018, ADR-042 §4): a fold over two relations.
//!
//! ```text
//! edge x → y  ≡  "a change of x re-runs an effect whose write may change y"
//!                                            a cycle = self-sustaining loop
//! ```
//!
//! A write may change its slot unless that is proven impossible
//! (`written::Change`), and an edge exists unless its convergence is proven
//! — the graph no longer looks for growth: a toggle `!on` closes an edge as
//! surely as a counter. What settles a write: it stores the slot's own
//! content; every write of its slot stores a value the slot held, current
//! or stale, so the slot never leaves its initial value (#223); it stores
//! one value known in advance and no other write moves
//! the slot away; it reads neither the trigger nor its own slot
//! (`Invariance::reads`) and crosses no call whose result may differ on
//! the same inputs (`guards::call_may_differ`, #218, #224), so
//! the re-run stores what the last run did — unless a read moved in
//! between, which is why every slot such a write reads is an edge into its
//! slot, trigger or not (#204); every
//! write of the slot moves it one way by a constant into a finite interval
//! (`moves_one_way`); or the guard proofs below.
//!
//! Nothing is walked here. The writes are the effect-region rows of
//! `slot_writers`, the re-run triggers the rows of `effect_triggers`, and the
//! graph is the product of the two, per effect, program-wide. An effect whose
//! re-run class (`triggers::Rerun`) is `Always` is read as one with no
//! dependency array: an edge from every slot its write reads. Edge strength:
//! - `Must`: the dep on x is the exact slot (must-rerun), or the effect
//!   surely re-runs after every render (no deps array, a fresh dep) ∧ the fresh write to
//!   y sits in a block on all paths of the body (must-reach) ∧ the written
//!   value is a new reference every call (`Change::Must`) ∧ so is every
//!   other write of y, program-wide: React re-renders on the batch's last
//!   value, and a later `setY(y)` in the same batch undoes the fresh one
//!   (#188) — or every write of y that runs without a user steps it one way
//!   from a bounded start, which changes it at every call as surely
//!   (`stepping_slots`, #144, #280) — ∧ the component stays mounted: every
//!   element that mounts it
//!   keeps it, and its parent stays in turn (#213). An all-must cycle ⇒
//!   Error.
//! - `May`: the dep is merely versioned by x, or the write is conditional,
//!   nested, deferred or imprecise.
//!
//! **The phase column decides what an effect-body write can sustain.** A
//! write the effect runs synchronously carries its block and may be Must. A
//! `Deferred` or `Cleanup` write runs on a later turn: a May edge, and in an
//! effect with no dependency array a May self-edge — the auto-run continuation
//! `.then(() => set(fresh))` re-runs after every render like the body does
//! (#26). A `Handler` write needs a user event per iteration and is not
//! self-sustaining: no edge (ADR-034's registrar proof). ⊤ is May, the
//! fire-more direction.
//!
//! **Convergence kill**: an edge is dropped when the write provably fires at
//! most once in the automatic loop — its dominating guards die once the
//! written value sits in the slot, under its own write and under every
//! other write of the slot program-wide, each taken with the invariant
//! facts that site ran under ([`converges_under_all_writes`], #154). A site
//! in another component has guards this component's env cannot read, so
//! such a slot is never killed; a handler row needs a user event and is not
//! a site. One kill, one proof, for the dep-driven same-slot edge too. The
//! proof reads facts over props only in a component whose props hold: no
//! write the loop can run moves a slot of an ancestor on the component tree,
//! and no effect of it reacts to another component's slot. Otherwise the
//! props may move on any cycle through it, whichever edge the cycle takes —
//! an effect with no deps array re-runs on them with no trigger row (#206).
//!
//! **The props node** `P_c` (#207): its in-edges are the ancestors' slots a
//! write the loop runs moves, so the props hold exactly when none enters
//! it. Out of it go an edge into a write that reads a prop of an effect a
//! prop re-runs, and a mount edge into every effect write of a component
//! that does not stay mounted, which fires again at each mount whatever its
//! certificates say. The node is eliminated: its out-edges are pushed from
//! each in-edge's slot, so every edge keeps its carrying effect.
//!
//! **What is a site** (#162): every non-handler row of an effect, render
//! or memo body — a `setter-in-render` write revives what it revives — and,
//! from a mount-only effect, only the rows that write another component's
//! slot: the component itself stays mounted and fires it once, but a child
//! the loop mounts and unmounts fires its `[]` effect on every round.
//!
//! **Sites converge by least fixpoint** (#160): a site proven to fire at
//! most once revives nothing indefinitely, so it is excluded from the
//! revivers of every other site, and the set grows until nothing more can
//! be proven. The graph then kills an edge when its write's site is in the
//! set, or when the site converges once its write is read as the part of its
//! value that churns (`churning_part`) — a `null` run stores no change.
//!
//! **Two arms, one relation** (ADR-020 item 2). A dep-driven edge whose write
//! lands in the very slot its deps read is `self_slot`: the self-churn arm's
//! partition. The cycle search skips it; the self-churn arm reads only it.
//! Every other edge is the graph arm's.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use crate::{
    domains::{
        AbstractEnv, Interval, StateValue,
        transfer::{as_arith, returns_no_input},
    },
    engine::{
        AnalysisResult, Change, ConvergedEval, EffectTrigger, HookKind, ProgramAnalysisResult,
        SlotWriter, WriterPhase, WriterRegion,
        dominance::on_all_paths,
        guards::{
            Invariance, LoopFacts, MemberWrites, SlotPath, WriteSite, call_may_differ,
            converges_under_all_writes, let_bindings, must_slot_paths, site_guards,
        },
        purity::{self, Kind},
        render_deps::written_names,
        setters::{must_alias_scopes, must_state_vals},
        store::{self, STORE_SLOT, body_writes},
        triggers::{Always, Rerun},
        triggers_of,
        written::{SiteEnvs, Written, churning_part, keeps_initial},
    },
    ir::{
        CompOrigin, ComponentId, ElementOrigin, ElementTarget, QualifiedSlot, SourceRange,
        bindings::{binds, must_param, nested_bodies},
        cfg::{CFG, Terminator},
        expr::{Expr, Prim, SPREAD_KEY_PREFIX, object_getter, object_member},
        hooks::HookEntry,
        module::ValueRef,
        stmt::Stmt,
        types::{BlockId, HookLabel, Symbol, Var},
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EdgeStrength {
    /// Dep merely versioned by `from`, or the write is conditional/imprecise.
    May,
    /// Exact-slot dep ∧ must-fresh write on all paths.
    Must,
}

#[derive(Debug, Clone)]
pub struct ChurnEdge {
    pub from: QualifiedSlot,
    pub to: QualifiedSlot,
    pub strength: EdgeStrength,
    /// Component whose effect (or render) carries this edge.
    pub component: ComponentId,
    pub carrier: Carrier,
    pub write_span: Option<SourceRange>,
    /// The edge exists because the carrying effect re-runs after every render
    /// (its re-run class, `engine::triggers::Rerun::Always`, or a call
    /// site's own), and why.
    pub always: Option<EveryRender>,
    /// A dep-driven edge from a slot into itself: the self-churn arm's
    /// partition (ADR-020 item 2). Never part of a cycle the graph reports.
    pub self_slot: bool,
    /// A must edge whose write changes its slot by a step from a bounded
    /// start, not by a new reference (`stepping_slots`, #144): what its
    /// message says the loop rests on.
    pub stepping: bool,
    /// What the edge rests on, as the build met it: a loop row's account of
    /// each step. No decision reads it.
    pub why: EdgeWhy,
}

/// How a change of an edge's `from` re-runs its carrier, and what stopped
/// the proof that its write settles: the facts the build decided the edge
/// on, kept for the row that reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EdgeWhy {
    pub reruns: Trigger,
    /// `None` when the write changes its slot at every run of it (a must
    /// write, `EdgeStrength::Must`'s write leg), or for a remount, whose
    /// fresh instance no certificate of the old one bounds.
    pub write: Option<Obstacle>,
}

/// How a change of an edge's `from` re-runs its carrier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// A dep of the effect is the slot itself.
    Dep,
    /// A dep is versioned by the slot: an alias, a member, a value computed
    /// from it.
    Versioned,
    /// A dep moves with the component's props, which a change of the slot,
    /// an ancestor's, may move (#207).
    Props,
    /// The effect re-runs after every render (`ChurnEdge::always` says why).
    EveryRender,
    /// The write reads the slot, which is no trigger: the next run a trigger
    /// causes stores what the read then holds (#204).
    Read,
    /// The component may remount when the slot moves, which runs its effects
    /// again (#207, #213).
    Mount,
    /// A render that writes the store runs again at each re-render (ADR-046).
    Render,
}

/// Why an edge's write is not proven to settle: the first of these that
/// holds of the writer row, in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Obstacle {
    /// It writes a library store: a may-write, never killed (ADR-046).
    Store,
    /// It sits in a listener, read as running wherever the program fires
    /// events (#219).
    Listener,
    /// It runs in code with no timing summary, at any time, a render
    /// included: a package's (`Handover::Package`) or other code's.
    Handed(crate::engine::Handover),
    /// It runs on a later turn: a timer, a continuation, a cleanup.
    Later,
    /// It changes its slot at every run, but an ancestor's guard or key may
    /// unmount the component in the batch that would re-run it (#213).
    Unmounted,
    /// Another write the loop runs may move the slot away from what it
    /// leaves there, so no guard of it is proven to stop it.
    Moved,
    /// It stores a new reference, but not on every path, or the slot has a
    /// write that may restore it (#188).
    Fresh,
    /// It may store a new value, and no guard of it is proven to stop it.
    Value,
    /// Its component defers a value that may be new at each render: React
    /// renders it again whether or not the write changes the slot (#558).
    Deferred,
}

/// What re-runs to carry an edge: an effect, or the render of the edge's
/// component, which writes the store from its body (ADR-046). A finding is
/// reported at an effect, never at a render.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Carrier {
    Effect(HookLabel),
    Render,
}

impl Carrier {
    /// The carrying effect, if an effect carries the edge.
    pub fn effect(self) -> Option<HookLabel> {
        match self {
            Carrier::Effect(l) => Some(l),
            Carrier::Render => None,
        }
    }
}

/// Why an effect re-runs after every render, as the edges it carries say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EveryRender {
    /// No dependency array, a dep that is a new reference every render, …
    pub why: Always,
    /// It surely does: a fresh dep the parent allocates is new only when the
    /// parent re-renders.
    pub surely: bool,
    /// Empty: the component's result says it, wherever it renders. Otherwise
    /// the parents through whose elements alone the dep is a new reference
    /// at every render, a fact their join loses (#175, #237): it re-runs
    /// after every render there, and only may elsewhere.
    pub through: BTreeSet<ComponentId>,
}

/// One churn cycle: indices into the edge list, in cycle order
/// (`edges[i].to == edges[i+1].from`, last wraps to first).
#[derive(Debug, Clone)]
pub struct ChurnCycle {
    pub edge_idx: Vec<usize>,
    pub all_must: bool,
    /// The cycle involves more than one component (slot owners or effect
    /// carriers) — severity is capped at Warning: cross-component must-rerun
    /// cannot be proven (prop deps are `Versioned`, never exact).
    pub cross_component: bool,
    /// The cycle goes through the store (ADR-046): every edge into it is a
    /// may-write, so the cycle is never all-must.
    pub store: bool,
}

/// The program's churn graph: every edge plus the cycles found in it.
///
/// Whole-program data — `build` reads every component — so it is computed
/// once per program and shared by every component's rule pass
/// ([`crate::engine::ProgramRelations`]).
pub struct ChurnGraph {
    pub edges: Vec<ChurnEdge>,
    pub cycles: Vec<ChurnCycle>,
    pub mounts: Mounts,
}

#[cfg(test)]
thread_local! {
    /// Test-only count of [`ChurnGraph::build`] calls on the current thread —
    /// the guard for issue #86 (built once per program, never once per
    /// component). Thread-local, so parallel tests never observe each other.
    pub(crate) static BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl ChurnGraph {
    pub fn build(result: &ProgramAnalysisResult) -> Self {
        #[cfg(test)]
        BUILDS.with(|n| n.set(n.get() + 1));
        let (tree, keep_shape) = component_tree(result);
        let unplaced = mounted_unplaced(result);
        let edges = build_edges(result, &tree, &unplaced);
        let cycles = if edges.is_empty() {
            Vec::new()
        } else {
            find_cycles(&edges)
        };
        let sites = tree
            .iter()
            .map(|(&c, els)| {
                let sites = els.iter().map(|e| (e.parent, e.placed.clone())).collect();
                (c, sites)
            })
            .collect();
        ChurnGraph {
            edges,
            cycles,
            mounts: Mounts {
                sites,
                unplaced,
                keep_shape,
            },
        }
    }

    /// Can a write of `slot`, another component's, re-run effect `label` of
    /// `comp` (#483)? Through the renders it causes, when a dep may move
    /// with them ([`crate::engine::triggers::deps_move_on_write`]), or
    /// through a remount of `comp` ([`Mounts::may_remount`]).
    pub fn reruns_on_write(
        &self,
        program: &ProgramAnalysisResult,
        comp: ComponentId,
        label: HookLabel,
        slot: QualifiedSlot,
    ) -> bool {
        crate::engine::triggers::deps_move_on_write(program, comp, label, slot)
            || self.mounts.may_remount(program, comp, slot.0)
    }
}

/// One element of a component: the component building it and, when that
/// component's output places it ([`placed_elements`]), the components it is
/// handed to as their children on the way.
type MountSite = (ComponentId, Option<Vec<ComponentId>>);

/// How the component tree mounts each component (#483).
#[derive(Debug, Default)]
pub struct Mounts {
    /// Per component, each element of it.
    sites: HashMap<ComponentId, Vec<MountSite>>,
    /// The components an element the tree does not place may mount
    /// ([`mounted_unplaced`]).
    unplaced: HashSet<ComponentId>,
    /// The components whose render keeps its shape ([`keeps_shape`]).
    keep_shape: HashSet<ComponentId>,
}

impl Mounts {
    /// May a write of a slot of `owner` remount `comp`? A component is
    /// remounted when one it is mounted under renders another type, key or
    /// position on its way. When every element on that way is placed, the
    /// way is the builders and the components they hand it to, which keep
    /// their shape; of the others, those `owner`'s render rebuilds on
    /// `comp`'s own build path remount it only through the guards and keys
    /// the churn graph's mount edges read (#207, #213), and the rest render
    /// on that write only through a hook: under `owner`, any; elsewhere,
    /// one that is no read of a context, which only a provider under
    /// `owner` would move. Fail closed on those, on another one `owner`'s
    /// render rebuilds, and on a way the analysis does not complete.
    pub fn may_remount(
        &self,
        program: &ProgramAnalysisResult,
        comp: ComponentId,
        owner: ComponentId,
    ) -> bool {
        let sites = |c: ComponentId| self.sites.get(&c).into_iter().flatten();
        let mut way: HashSet<ComponentId> = HashSet::from([comp]);
        let mut stack = vec![comp];
        while let Some(c) = stack.pop() {
            if self.unplaced.contains(&c) || !program.was_inter_analyzed(c) {
                return true;
            }
            if program
                .call_graph
                .callers_of(c)
                .iter()
                .any(|x| !sites(c).any(|(b, _)| b == x))
            {
                return true;
            }
            for (b, placed) in sites(c) {
                let Some(carriers) = placed else {
                    return true;
                };
                for &x in std::iter::once(b).chain(carriers) {
                    if way.insert(x) {
                        stack.push(x);
                    }
                }
            }
        }
        // The components of the way `owner`'s render rebuilds, and those
        // under it, the components their elements are handed to included;
        // and `comp`'s builders, all the way up.
        let below = |handed: bool| {
            let mut set: HashSet<ComponentId> = HashSet::from([owner]);
            let mut grew = true;
            while grew {
                grew = false;
                for &x in &way {
                    if !set.contains(&x)
                        && sites(x).any(|(b, placed)| {
                            set.contains(b)
                                || (handed && placed.iter().flatten().any(|k| set.contains(k)))
                        })
                    {
                        set.insert(x);
                        grew = true;
                    }
                }
            }
            set
        };
        let (rebuilt, under) = (below(false), below(true));
        let mut built_above: HashSet<ComponentId> = HashSet::new();
        let mut stack = vec![comp];
        while let Some(x) = stack.pop() {
            for (b, _) in sites(x) {
                if built_above.insert(*b) {
                    stack.push(*b);
                }
            }
        }
        way.iter()
            .filter(|&&x| x != comp && !self.keep_shape.contains(&x))
            .any(|x| {
                if rebuilt.contains(x) {
                    return !built_above.contains(x);
                }
                let under = under.contains(x);
                program.components.get(x).is_none_or(|r| {
                    r.hooks.iter().any(|h| match h {
                        HookEntry::Custom {
                            name,
                            import_source,
                            ..
                        } if import_source.as_deref() == Some("react") => match name.as_str() {
                            "useId" | "useDebugValue" | "useImperativeHandle" => false,
                            "useContext" => under,
                            _ => true,
                        },
                        HookEntry::Custom { .. } => true,
                        _ => false,
                    })
                })
            })
    }
}

/// The slot a writer row writes, qualified by its owner.
fn node_of(component: ComponentId, w: &SlotWriter) -> QualifiedSlot {
    (w.owner.unwrap_or(component), w.slot)
}

/// The slots that never leave their initial value: every write of the slot,
/// program-wide, stores a value it held, and its setter reaches nothing the
/// rows do not describe (`written::keeps_initial`, #223).
fn initial_only_slots(result: &ProgramAnalysisResult) -> HashSet<QualifiedSlot> {
    let mut rows: HashMap<QualifiedSlot, Vec<&Written>> = HashMap::new();
    for (&c, r) in &result.components {
        for w in &r.slot_writers {
            rows.entry(node_of(c, w)).or_default().push(&w.written);
        }
    }
    let mut escaping: HashMap<ComponentId, HashSet<HookLabel>> = HashMap::new();
    rows.into_iter()
        .filter(|((owner, label), written)| {
            let escapes = match result.components.get(owner) {
                Some(r) => escaping
                    .entry(*owner)
                    .or_insert_with(|| r.escaping_slots())
                    .contains(label),
                None => true,
            };
            keeps_initial(written.iter().copied(), escapes)
        })
        .map(|(slot, _)| slot)
        .collect()
}

/// The slots every write of which moves the slot the same way at every call
/// (#144, #280). The slot starts at an integer within ±2^50, its setter
/// reaches nothing the rows do not describe, and each write of it
/// program-wide, an event handler's included, stores its own read plus an
/// integer step `δ`, 1 ≤ |δ| ≤ 2^20, of one sign for all of them. A handler
/// waits for no user when something dispatches its event, which code the
/// analysis does not see may do (a computed `el[m]()`, a bound `click`, a
/// library), so its write is in the batch it may restore (#313). Value steps
/// start from the committed value and updaters add to the running one, so a
/// batch moves the slot strictly one way and no write in it restores where it
/// started, however many writes of it run in the batch: `same_tick` is a may
/// fact (#313), a write it pairs with nothing may still run twice, which only
/// adds steps of the same sign. The integers it holds stay exact, below 2^51,
/// for 2^30 / k batches when a batch runs k writes of the slot — past the 50
/// nested updates React stops a loop at, the cutoff a loop claim rests on,
/// unless one batch runs 2^24 of them. A start the bound misses is not
/// claimed: `n + 1` is `n` from 2^53 on, and at ±∞.
fn stepping_slots(result: &ProgramAnalysisResult) -> HashSet<QualifiedSlot> {
    const START: f64 = (1u64 << 50) as f64;
    const STEP: f64 = (1u64 << 20) as f64;
    let within =
        |i: &Interval, lo: f64, hi: f64| i.is_int && !i.is_bottom() && lo <= i.lo && i.hi <= hi;
    let mut rows: HashMap<QualifiedSlot, Vec<(ComponentId, &SlotWriter)>> = HashMap::new();
    for (&c, r) in &result.components {
        for w in &r.slot_writers {
            rows.entry(node_of(c, w)).or_default().push((c, w));
        }
    }
    rows.into_iter()
        .filter(|((owner, label), ws)| {
            let Some(r) = result.components.get(owner) else {
                return false;
            };
            let steps: Option<Vec<Interval>> = ws
                .iter()
                .map(|(_, w)| w.written.step.filter(|_| !w.same_tick))
                .collect();
            steps.is_some_and(|ds| {
                !ds.is_empty()
                    && (ds.iter().all(|d| within(d, 1.0, STEP))
                        || ds.iter().all(|d| within(d, -STEP, -1.0)))
            }) && as_arith(&r.state_init.get(*label)).is_some_and(|s| within(&s, -START, START))
                && !r.escaping_slots().contains(label)
        })
        .map(|(slot, _)| slot)
        .collect()
}

/// Does the render read a held value — a summary marker whose result, or a
/// member of it, moves with the store (ADR-046)? Such a component re-renders
/// when the store is written, and hands its children new props.
fn reads_held(render_cfg: &CFG) -> bool {
    use crate::ir::expr::{MarkerVal, SummaryValue};
    fn held(sv: &SummaryValue) -> bool {
        match sv {
            SummaryValue::Held | SummaryValue::StoreWriter { stable: false } => true,
            SummaryValue::Shape { members, .. } => members.iter().any(|(_, m)| held(m)),
            _ => false,
        }
    }
    fn walk(e: &Expr) -> bool {
        if let Expr::HookMarker(_, MarkerVal::Summary(sv)) = e
            && held(sv)
        {
            return true;
        }
        let mut found = false;
        e.for_each_child(&mut |c| found |= walk(c));
        found
    }
    let mut found = false;
    render_cfg.for_each_expr(&mut |e| found |= walk(e));
    found
}

/// One element of a component in another one's render: where it mounts.
struct Element<'a> {
    /// The component whose render builds the element, and hands it its
    /// props.
    parent: ComponentId,
    /// The element is built inside a closure (`items.map(i => <Child/>)`),
    /// which mounts it once per item the loop may add.
    closure: bool,
    /// What must hold still in the parent for the element to stay mounted:
    /// the guards of its block and its `key`.
    held: Vec<&'a Expr>,
    /// When the element sits in the parent's output ([`placed_elements`]),
    /// the components it is handed to on the way, as their children, each
    /// of which keeps its shape: only the parent's render mounts it, under
    /// `held`, and under theirs.
    placed: Option<Vec<ComponentId>>,
}

/// The program's component tree, child → the elements that mount it (#213).
/// A component another one renders only through a value the lowering cannot
/// place (`origin: None`) has no element here: [`mounted_unplaced`] says
/// which components that may be.
type ComponentTree<'a> = HashMap<ComponentId, Vec<Element<'a>>>;

/// The components an element the tree does not place may mount (#313), so
/// that nothing proves they stay mounted: one a module reads as a value (a
/// ternary or a collection of components, a prop a library mounts, a lazy
/// import), one whose name several components share, every component of a
/// file an element names under a definition the table does not resolve (a
/// default export under another name, a barrel), and one that renders
/// itself. A component outside all of them is mounted only by the elements
/// of the tree, or is a root.
fn mounted_unplaced(result: &ProgramAnalysisResult) -> HashSet<ComponentId> {
    let table = &result.component_table;
    let modules = &result.module_table;
    let graph = modules.re_export_graph();
    let defines = |p: &std::path::Path, n: &str| {
        table
            .id_of(&CompOrigin {
                file: p.to_path_buf(),
                name: n.to_string(),
            })
            .is_some()
    };
    let mut out: HashSet<ComponentId> = HashSet::new();
    // Any definition of `file`, and of the files it re-exports from.
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    let named = |file: &std::path::Path, name: &str, out: &mut HashSet<ComponentId>| {
        let (f, n) = graph
            .origin(file, name, &defines)
            .unwrap_or_else(|| (file.to_path_buf(), name.to_string()));
        match table.id_of(&CompOrigin { file: f, name: n }) {
            Some(id) => {
                out.insert(id);
            }
            None => out.extend(table.ids_named(name)),
        }
    };
    for path in modules.paths() {
        for r in modules.facts(path).map_or(&[][..], |f| &f.value_refs) {
            match r {
                ValueRef::Named(file, name) => named(file, name, &mut out),
                ValueRef::File(file) => files.push(file.clone()),
            }
        }
    }
    for r in &result.components {
        r.1.render_cfg.for_each_expr(&mut |e| {
            walk_elements(e, &mut |name, origin| {
                // An element of unseen code mounts none of the program's
                // components (#389).
                let origin = match origin {
                    // `walk_elements` hands no scope's binding, only the
                    // names it aliases.
                    Some(ElementOrigin::Unseen | ElementOrigin::Local(_)) => return,
                    Some(ElementOrigin::Program(o)) => Some(o),
                    None => None,
                };
                let by_origin = origin
                    .and_then(|o| graph.origin(&o.file, &o.name, &defines))
                    .and_then(|(file, name)| table.id_of(&CompOrigin { file, name }));
                match by_origin {
                    Some(child) if child == *r.0 => {
                        out.insert(child);
                    }
                    Some(_) => {}
                    None => {
                        let same: Vec<ComponentId> = table.ids_named(name).collect();
                        if same.len() > 1 {
                            out.extend(same.iter().copied());
                        } else if same.as_slice() == [*r.0] {
                            out.insert(*r.0);
                        }
                        if let Some(o) = origin
                            && same.is_empty()
                        {
                            files.push(o.file.clone());
                        }
                    }
                }
            });
        });
    }
    let mut seen: HashSet<std::path::PathBuf> = HashSet::new();
    while let Some(file) = files.pop() {
        if !seen.insert(file.clone()) {
            continue;
        }
        out.extend(
            table
                .ids()
                .filter(|&id| table.origin(id).is_some_and(|o| o.file == file)),
        );
        if let Some(facts) = modules.facts(&file) {
            for (_, from, imported) in &facts.re_exports.named {
                named(from, imported, &mut out);
                files.push(from.clone());
            }
            files.extend(facts.re_exports.star.iter().cloned());
        }
    }
    out
}

/// Every element under `e`, closures included: its tag as written and the
/// component the lowering proved it names — for one whose name a scope
/// binds, each name its binding aliases (#392); what else it may mount, a
/// value, is read as one ([`ValueRef`]).
fn walk_elements<'a>(e: &'a Expr, f: &mut dyn FnMut(&'a str, Option<&'a ElementOrigin>)) {
    if let Expr::CompApp { name, origin, .. } = e {
        for (name, origin) in ElementOrigin::named(name, origin.as_ref()) {
            f(name, origin.map(Arc::as_ref));
        }
    }
    if let Expr::FnLit { body_cfg, .. } = e {
        body_cfg.for_each_expr(&mut |x| walk_elements(x, f));
    }
    e.for_each_child(&mut |c| walk_elements(c, f));
}

/// The component tree, and the components a placed element was found to be
/// handed to that keep their shape ([`keeps_shape`]).
fn component_tree(result: &ProgramAnalysisResult) -> (ComponentTree<'_>, HashSet<ComponentId>) {
    /// Every node under `e`, with whether it sits inside a closure.
    fn walk<'a>(e: &'a Expr, closure: bool, f: &mut dyn FnMut(&'a Expr, bool)) {
        f(e, closure);
        if let Expr::FnLit { body_cfg, .. } = e {
            body_cfg.for_each_expr(&mut |x| walk(x, true, f));
        }
        e.for_each_child(&mut |c| walk(c, closure, f));
    }
    /// The element `e` of `parent` mounts its child under `guards`, when `e`
    /// is a component element.
    fn place<'a>(
        tree: &mut ComponentTree<'a>,
        table: &crate::ir::ComponentTable,
        parent: ComponentId,
        (e, closure): (&'a Expr, bool),
        guards: &[&'a Expr],
        placed: &HashMap<*const Expr, Vec<ComponentId>>,
    ) {
        let Expr::CompApp {
            name,
            origin,
            props,
            ..
        } = e
        else {
            return;
        };
        // As the engine resolves the child it analyses — none for an element
        // of unseen code (#389), each name the binding of a name a scope
        // binds aliases (#392) — and, for one whose import leads to no
        // component, the one component of that name.
        for (name, origin) in ElementOrigin::named(name, origin.as_ref()) {
            let child = match table.element(name, origin.map(Arc::as_ref)) {
                ElementTarget::Component(child) => child,
                ElementTarget::Unseen | ElementTarget::Ambiguous | ElementTarget::Value => {
                    continue;
                }
                ElementTarget::Unresolved => match table.ids_named(name).collect::<Vec<_>>()[..] {
                    [child] => child,
                    _ => continue,
                },
            };
            if child == parent {
                continue;
            }
            let mut held = guards.to_vec();
            if let Expr::ObjectLit { fields, .. } = props.peel_ts()
                && let Some(key) = object_member(fields, "key")
            {
                held.push(key);
            }
            tree.entry(child).or_default().push(Element {
                parent,
                closure,
                held,
                placed: placed
                    .get(&(e as *const Expr))
                    .filter(|_| !closure)
                    .cloned(),
            });
        }
    }
    let table = &result.component_table;
    let mut tree: ComponentTree = HashMap::new();
    let mut shapes: HashMap<ComponentId, bool> = HashMap::new();
    for (&parent, r) in &result.components {
        let cfg = &r.render_cfg;
        let placed = placed_elements(r, table, &mut |c| keeps_shape(c, result, &mut shapes));
        for block in cfg.blocks.values() {
            let guards: Vec<&Expr> = site_guards(cfg, block.id)
                .into_iter()
                .map(|(c, _)| c)
                .collect();
            block.for_each_expr(&mut |e| {
                walk(e, false, &mut |e, closure| {
                    place(&mut tree, table, parent, (e, closure), &guards, &placed)
                });
            });
        }
        // A hook's body — a `useCallback`'s or a `useMemo`'s, which the
        // render reads only as the hook's value, an effect's, a handler's —
        // is a closure the render does not place: what it builds mounts at
        // any of its runs, as a `.map` callback's does. A component a custom
        // hook's `useCallback` renders, which an element takes as its type
        // (`const { XModal } = useXModal(); <XModal />`), is mounted there
        // (#392).
        for hook in &r.hooks {
            if let Some(body) = hook.body_cfg() {
                body.for_each_expr(&mut |e| {
                    walk(e, true, &mut |e, closure| {
                        place(&mut tree, table, parent, (e, closure), &[], &placed)
                    });
                });
            }
        }
    }
    let keep_shape = shapes
        .into_iter()
        .filter(|(_, k)| *k)
        .map(|(c, _)| c)
        .collect();
    (tree, keep_shape)
}

/// The component elements `r`'s render places in its output (#483), each
/// with the components of the program it is handed to as their children on
/// the way: one written in a returned expression through host elements,
/// arrays, providers of a context the file proves and the children of a
/// component whose render keeps its shape (`keeps`, [`keeps_shape`]), with
/// no `key` above it and a type the file names; or held by a name the render
/// uses there alone, bound under at least the return's guards (a `&&` or a
/// ternary in JSX lowers to one). Any other element — bound to a name used
/// elsewhere, handed to another component, a call or a hook, built in a
/// closure — is mounted by whatever renders it.
fn placed_elements(
    r: &AnalysisResult<StateValue>,
    table: &crate::ir::ComponentTable,
    keeps: &mut dyn FnMut(ComponentId) -> bool,
) -> HashMap<*const Expr, Vec<ComponentId>> {
    /// What an element of the output hands its children to.
    enum Carrier {
        /// A provider of a context the file proves: React's, which renders
        /// its children as they are.
        Provider,
        /// A component of the program whose render keeps its shape.
        Keeps(ComponentId),
    }
    struct Walk<'a, 'k> {
        r: &'a AnalysisResult<StateValue>,
        table: &'a crate::ir::ComponentTable,
        keeps: &'k mut dyn FnMut(ComponentId) -> bool,
        uses: HashMap<&'a str, usize>,
        bindings: HashMap<&'a str, Vec<(BlockId, &'a Expr)>>,
        out: HashMap<*const Expr, Vec<ComponentId>>,
    }
    impl<'a> Walk<'a, '_> {
        fn walk(&mut self, e: &'a Expr, guards: &[(&'a Expr, bool)], carriers: &[ComponentId]) {
            match e.peel_ts() {
                c @ Expr::CompApp {
                    name,
                    props,
                    origin,
                    value: None,
                    ..
                } if !matches!(origin.as_deref(), Some(ElementOrigin::Local(_))) => {
                    self.out.insert(c as *const Expr, carriers.to_vec());
                    let inner = match self.carrier(name, origin.as_deref()) {
                        _ if keyed(props) => return,
                        Some(Carrier::Provider) => carriers.to_vec(),
                        Some(Carrier::Keeps(k)) => [carriers, &[k]].concat(),
                        None => return,
                    };
                    if let Expr::ObjectLit { fields, .. } = props.peel_ts()
                        && let Some(children) = object_member(fields, "children")
                    {
                        self.walk(children, guards, &inner);
                    }
                }
                Expr::NativeElem {
                    props, children, ..
                } if !keyed(props) => {
                    for c in children {
                        self.walk(c, guards, carriers);
                    }
                }
                Expr::ArrayLit { elems, .. } => {
                    for c in elems {
                        self.walk(c, guards, carriers);
                    }
                }
                Expr::Var(v) if self.uses.get(v.as_str()) == Some(&1) => {
                    let cfg = &self.r.render_cfg;
                    for (block, rhs) in self.bindings.get(v.as_str()).cloned().unwrap_or_default() {
                        let at = site_guards(cfg, block);
                        if guards
                            .iter()
                            .all(|(g, t)| at.iter().any(|(h, u)| std::ptr::eq(*g, *h) && t == u))
                        {
                            self.walk(rhs, guards, carriers);
                        }
                    }
                }
                _ => {}
            }
        }
        fn carrier(&mut self, name: &str, origin: Option<&ElementOrigin>) -> Option<Carrier> {
            if matches!(
                origin,
                Some(ElementOrigin::Unseen | ElementOrigin::Local(_))
            ) {
                return None;
            }
            let base = crate::engine::render_deps::provided_context_name(name);
            if matches!(
                self.r.module_consts.get(base),
                Some(crate::ir::ModuleConstInit::Context(_))
            ) {
                return Some(Carrier::Provider);
            }
            match self.table.element(name, origin) {
                ElementTarget::Component(c) if (self.keeps)(c) => Some(Carrier::Keeps(c)),
                _ => None,
            }
        }
    }
    fn count<'a>(e: &'a Expr, uses: &mut HashMap<&'a str, usize>) {
        match e {
            Expr::Var(v) => *uses.entry(v.as_str()).or_default() += 1,
            Expr::FnLit { body_cfg, .. } => body_cfg.for_each_expr(&mut |x| count(x, uses)),
            _ => {}
        }
        e.for_each_child(&mut |c| count(c, uses));
    }
    let cfg = &r.render_cfg;
    let mut uses: HashMap<&str, usize> = HashMap::new();
    let mut bindings: HashMap<&str, Vec<(BlockId, &Expr)>> = HashMap::new();
    for block in cfg.blocks.values() {
        for stmt in &block.stmts {
            if let Stmt::Let { var, rhs, .. } | Stmt::Assign { var, rhs, .. } = stmt {
                bindings
                    .entry(var.as_str())
                    .or_default()
                    .push((block.id, rhs));
            }
            stmt.for_each_expr(&mut |e| count(e, &mut uses));
        }
        if let Terminator::Return(e, _) = &block.term {
            count(e, &mut uses);
        }
    }
    for hook in &r.hooks {
        for e in hook.call_exprs() {
            count(e, &mut uses);
        }
        if let Some(body) = hook.body_cfg() {
            body.for_each_expr(&mut |e| count(e, &mut uses));
        }
    }
    let mut w = Walk {
        r,
        table,
        keeps,
        uses,
        bindings,
        out: HashMap::new(),
    };
    for block in cfg.blocks.values() {
        if let Terminator::Return(e, _) = &block.term {
            let guards = site_guards(cfg, block.id);
            w.walk(e, &guards, &[]);
        }
    }
    w.out
}

/// Does the props object hold a `key`, or a spread that may?
fn keyed(props: &Expr) -> bool {
    match props.peel_ts() {
        Expr::ObjectLit { fields, .. } => fields
            .iter()
            .any(|(k, _)| k == "key" || k.starts_with(SPREAD_KEY_PREFIX)),
        _ => true,
    }
}

/// Does `c`'s render build the same tree at every render (#483): one path
/// through it, no call, no `key`, and no element but host elements and
/// providers of contexts its file proves, in its render and in the bodies
/// of its memos? Then whatever it is handed and renders keeps its type, key
/// and position: its render remounts nothing. A component met again while
/// its answer is pending does not.
fn keeps_shape(
    c: ComponentId,
    result: &ProgramAnalysisResult,
    memo: &mut HashMap<ComponentId, bool>,
) -> bool {
    if let Some(&k) = memo.get(&c) {
        return k;
    }
    memo.insert(c, false);
    fn plain(e: &Expr, consts: &HashMap<Var, crate::ir::ModuleConstInit>) -> bool {
        let here = match e {
            Expr::Call { .. } | Expr::New { .. } => false,
            Expr::CompApp {
                name,
                props,
                origin,
                value,
                ..
            } => {
                value.is_none()
                    && !matches!(
                        origin.as_deref(),
                        Some(ElementOrigin::Unseen | ElementOrigin::Local(_))
                    )
                    && matches!(
                        consts.get(crate::engine::render_deps::provided_context_name(name)),
                        Some(crate::ir::ModuleConstInit::Context(_))
                    )
                    && !keyed(props)
            }
            Expr::NativeElem { props, .. } => !keyed(props),
            Expr::FnLit { body_cfg, .. } => !body_builds_elements(body_cfg),
            _ => true,
        };
        let mut ok = here;
        e.for_each_child(&mut |x| ok = ok && plain(x, consts));
        ok
    }
    fn body_builds_elements(cfg: &CFG) -> bool {
        fn builds(e: &Expr) -> bool {
            let mut found = matches!(e, Expr::CompApp { .. } | Expr::NativeElem { .. })
                || matches!(e, Expr::FnLit { body_cfg, .. } if body_builds_elements(body_cfg));
            e.for_each_child(&mut |x| found = found || builds(x));
            found
        }
        let mut found = false;
        cfg.for_each_expr(&mut |e| found = found || builds(e));
        found
    }
    fn one_path(cfg: &CFG) -> bool {
        cfg.blocks
            .values()
            .all(|b| !matches!(b.term, Terminator::Branch { .. }))
    }
    let k = result.components.get(&c).is_some_and(|r| {
        let consts = &r.module_consts;
        let mut ok = one_path(&r.render_cfg);
        r.render_cfg
            .for_each_expr(&mut |e| ok = ok && plain(e, consts));
        ok && r.hooks.iter().all(|h| match h {
            HookEntry::Memo { body_cfg, .. } => {
                let mut ok = one_path(body_cfg);
                body_cfg.for_each_expr(&mut |e| ok = ok && plain(e, consts));
                ok
            }
            _ => h.body_cfg().is_none_or(|b| !body_builds_elements(b)),
        })
    });
    memo.insert(c, k);
    k
}

/// Every component whose render builds `c`'s element or an ancestor's: the
/// components whose re-render may hand `c` new props.
fn ancestors(c: ComponentId, tree: &ComponentTree<'_>) -> HashSet<ComponentId> {
    let mut seen: HashSet<ComponentId> = HashSet::new();
    let mut stack = vec![c];
    while let Some(x) = stack.pop() {
        for e in tree.get(&x).into_iter().flatten() {
            if seen.insert(e.parent) {
                stack.push(e.parent);
            }
        }
    }
    seen
}

/// Build all churn edges of the program, on its component tree and the
/// components an element the tree does not place may mount.
fn build_edges(
    result: &ProgramAnalysisResult,
    tree: &ComponentTree<'_>,
    unplaced: &HashSet<ComponentId>,
) -> Vec<ChurnEdge> {
    // Per-component facts the proofs read.
    struct CompCtx<'a> {
        /// What the invariance proofs read ([`LoopFacts`]).
        facts: LoopFacts<'a>,
        /// The names the render binds to a slot's read on every path, no
        /// other body rebinding them (`setters::must_state_vals`): what the
        /// proofs may read as the slot itself (#210, #222).
        must_state_vals: HashMap<Var, HookLabel>,
        /// `must_state_vals` with the names bound to a member path of a
        /// slot's read (`guards::must_slot_paths`, #244): what the
        /// convergence proof reads a guard's names through.
        slot_paths: HashMap<Var, SlotPath>,
        /// The member writes into each slot's object, in any body (#252).
        members: MemberWrites<'a>,
        /// Every body but the render, with its parameters
        /// (`setters::must_alias_scopes`).
        scopes: Vec<(&'a [Var], &'a CFG)>,
        /// The props hold across every loop the component's edges can be on:
        /// no write the loop can run moves a slot of an ancestor (#206), and
        /// no effect of the component reacts to another component's slot.
        /// Otherwise the props may move on any cycle through the component —
        /// the proofs then read no fact over them. An effect with no deps
        /// array has no trigger row, so the rows alone cannot say it.
        props_hold: bool,
        /// The render exit env: what the proofs narrow from.
        exit: AbstractEnv<StateValue>,
    }
    // Per-effect facts, gathered first so the write sites of every slot are
    // known program-wide before any convergence kill is attempted (see
    // module doc).
    struct EffectFacts<'a> {
        comp: ComponentId,
        comp_result: &'a AnalysisResult<StateValue>,
        body_cfg: &'a CFG,
        effect_label: HookLabel,
        /// The effect re-runs after every render, why, and whether that is
        /// certain: what its no-dependency-array path reads.
        always: Option<EveryRender>,
        deps: &'a [Expr],
        triggers: Vec<&'a EffectTrigger>,
        exact_local: HashSet<HookLabel>,
        versioned: HashSet<QualifiedSlot>,
        /// A dep may move with the props: `P_c` is a trigger (#207).
        props: bool,
        /// A dep is read from a context that moves when a provider of it
        /// renders: the props node of each component building one is a
        /// trigger (#423).
        providers: Vec<ComponentId>,
        writes: Vec<&'a SlotWriter>,
    }
    /// One write site of a slot, with the body it sits in (module doc,
    /// "What is a site").
    struct SiteRef<'a> {
        comp: ComponentId,
        cfg: &'a CFG,
        row: &'a SlotWriter,
    }

    let mut all_sites: Vec<SiteRef> = Vec::new();
    let mut ctxs: HashMap<ComponentId, CompCtx> = HashMap::new();
    let mut facts: Vec<EffectFacts> = Vec::new();

    // A module name any component writes moves between two runs of any
    // component's effect: the union is program-wide, as `render_deps` reads
    // it.
    let module_written: HashSet<Var> = result.components.values().flat_map(written_names).collect();
    // A visible write of the store in any body the loop can run moves every
    // held value program-wide (#161, ADR-046): a body that writes it anywhere,
    // nested closures included, or a row the writer walk placed outside a
    // handler.
    let store_moves = result.components.values().any(|c| {
        let render = store::bindings(&c.render_cfg, &c.store_exports);
        body_writes(&c.render_cfg, &render)
            || c.hooks
                .iter()
                .filter(|h| !matches!(h, HookEntry::Handler { .. }))
                .filter_map(HookEntry::body_cfg)
                .any(|b| body_writes(b, &render))
            || c.slot_writers
                .iter()
                .any(|w| w.writes_store() && w.phase != WriterPhase::Handler)
    });

    // The components a write the loop can run may move a slot of: a write
    // through a callback prop included, so wherever it sits — the child
    // itself, a sibling subtree (#206).
    let moved: HashSet<QualifiedSlot> = result
        .components
        .iter()
        .flat_map(|(&c, r)| {
            r.slot_writers
                .iter()
                .filter(|w| w.phase != WriterPhase::Handler)
                .map(move |w| node_of(c, w))
        })
        .collect();
    // A store trigger row is live only when some write the loop can run
    // writes the store: otherwise nothing moves it.
    let store_written = moved.contains(&STORE_SLOT);
    let live = |t: &&EffectTrigger| store_written || t.slot != STORE_SLOT;
    // The components whose render reads a held value, or calls a hook that
    // subscribes it to the store: a write of the store re-renders them
    // (ADR-046, #499).
    let subscribers: HashSet<ComponentId> = result
        .components
        .iter()
        .filter(|(_, r)| r.reads_store || reads_held(&r.render_cfg))
        .map(|(&c, _)| c)
        .collect();
    // The props node `P_c` (#207), by its in-edges: every slot of an
    // ancestor some write the loop can run moves — `P_parent → P_c` is
    // folded in, the ancestors being transitive — and the store, when an
    // ancestor reads it. An edge out of `P_c` is pushed from each of them,
    // so every edge stays a slot-to-slot write edge with its carrying effect.
    let props_in: HashMap<ComponentId, Vec<QualifiedSlot>> = result
        .components
        .keys()
        .map(|&c| {
            let up = ancestors(c, tree);
            let mut v: Vec<QualifiedSlot> = moved
                .iter()
                .filter(|s| up.contains(&s.0))
                .copied()
                .collect();
            if store_written && up.iter().any(|a| subscribers.contains(a)) {
                v.push(STORE_SLOT);
            }
            v.sort();
            (c, v)
        })
        .collect();

    for (&comp, comp_result) in &result.components {
        let cfg = &comp_result.render_cfg;
        let scopes = must_alias_scopes(cfg, &comp_result.hooks);
        let must_state_vals = must_state_vals(cfg, &scopes);
        let slot_paths = must_slot_paths(cfg, &scopes, &must_state_vals);
        ctxs.insert(
            comp,
            CompCtx {
                facts: LoopFacts::of(comp_result, &module_written),
                must_state_vals,
                slot_paths,
                members: MemberWrites::of(comp_result),
                scopes,
                // An effect's rows: a memo's write is a render-phase write,
                // whose re-runs the render's own sites already stand for.
                // The store is read here as the proofs read it before it
                // was a node (#161): a store write moves no prop they read
                // (`docs/limitations.md`).
                props_hold: comp_result
                    .effect_triggers
                    .iter()
                    .filter(|t| {
                        comp_result
                            .effect_info
                            .get(&t.hook)
                            .is_some_and(|i| i.kind == HookKind::Effect)
                    })
                    .all(|t| t.slot.0 == comp || t.slot == STORE_SLOT)
                    && comp_result.effect_providers.is_empty()
                    && props_in[&comp].iter().all(|s| *s == STORE_SLOT),
                exit: comp_result.exit_env(),
            },
        );
    }

    // Which components stay mounted across the loop, on the component tree
    // (#162, #213). One an element the tree does not place may mount does
    // not: nothing says what that element is under (#313).
    let mut stays_memo: HashMap<ComponentId, bool> = unplaced.iter().map(|&c| (c, false)).collect();
    let kept_mounted: HashMap<ComponentId, bool> = result
        .components
        .keys()
        .map(|&c| {
            (
                c,
                stays(c, tree, result, &ctxs, store_moves, &mut stays_memo),
            )
        })
        .collect();

    for (&comp, comp_result) in &result.components {
        let cfg = &comp_result.render_cfg;
        let hook = |label: HookLabel| comp_result.hooks.iter().find(|h| h.label() == label);
        // Mount-only effects fire once for a component that stays mounted —
        // but only an array the engine knows is empty says so.
        let mount_only = |label: HookLabel| comp_result.rerun(label) == Some(Rerun::MountOnly);
        for w in comp_result
            .slot_writers
            .iter()
            .filter(|w| w.phase != WriterPhase::Handler)
        {
            let body = match w.region {
                WriterRegion::Render => Some(cfg),
                WriterRegion::Effect(l) if mount_only(l) => match w.owner {
                    // The component itself stays mounted and fires it once.
                    None => None,
                    // A child the loop mounts and unmounts fires it every
                    // round.
                    Some(_) if kept_mounted[&comp] => None,
                    Some(_) => hook(l).and_then(HookEntry::body_cfg),
                },
                WriterRegion::Effect(l) | WriterRegion::Memo(l) => {
                    hook(l).and_then(HookEntry::body_cfg)
                }
                // A callback's writes are rows of the body that calls it.
                WriterRegion::Callback(_) | WriterRegion::Handler(_) => None,
            };
            if let Some(body) = body {
                all_sites.push(SiteRef {
                    comp,
                    cfg: body,
                    row: w,
                });
            }
        }
        for hook in &comp_result.hooks {
            let HookEntry::Effect {
                label,
                body_cfg,
                deps,
                ..
            } = hook
            else {
                continue;
            };
            if mount_only(*label) {
                continue;
            }
            // Every non-handler write row of the body, any freshness: a
            // `setX(null)` still revives guards, so it must block convergence
            // kills on X.
            let writes: Vec<&SlotWriter> = comp_result
                .slot_writers
                .iter()
                .filter(|w| w.region == WriterRegion::Effect(*label))
                .filter(|w| w.phase != WriterPhase::Handler)
                .collect();
            if writes.is_empty() {
                continue;
            }
            let triggers: Vec<&EffectTrigger> = triggers_of(&comp_result.effect_triggers, *label)
                .filter(live)
                .collect();
            let mut exact_local: HashSet<HookLabel> = HashSet::new();
            let mut versioned: HashSet<QualifiedSlot> = HashSet::new();
            for t in &triggers {
                if t.exact {
                    exact_local.insert(t.slot.1);
                } else {
                    versioned.insert(t.slot);
                }
            }
            let deps = deps.list().map_or(&[][..], |d| d.as_slice());
            // An effect that re-runs after every render is read the way one
            // with no deps array is. Certain when it has none, or when a dep
            // is a new reference at every render — the same reading of
            // "fresh" as a write's (`restorable` below): a reference that
            // holds while props hold is a prop the parent allocated, the same
            // when the component re-renders alone. An unreadable deps
            // argument or a ref's contents only may re-run it (#212, #201).
            // Where the result, the join of every call site's input, says
            // nothing, a dep fresh under one element's input alone re-runs it
            // after every render through that element (#237): a possible
            // re-run, since another element may hand it a stable value. A
            // join that only may re-run it (a stable and a fresh input are
            // `MayBeFresh`, #304) says no more than that element does.
            let joined = comp_result.rerun(*label).and_then(Rerun::always);
            let through = || {
                result
                    .call_graph
                    .fresh_through(comp, *label)
                    .into_iter()
                    .next()
                    .map(|(i, through)| EveryRender {
                        why: Always::FreshDep(i),
                        surely: false,
                        through,
                    })
            };
            let site = match joined {
                Some(Always::MutableDep(_)) | None => through(),
                _ => None,
            };
            // Surely, a fresh dep re-runs the effect after every render of
            // this component only where this render allocates it: a prop, a
            // context value or a default over a prop is new only when the
            // parent renders (#309).
            let always = match joined {
                _ if site.is_some() => site,
                Some(why) => Some(EveryRender {
                    why,
                    surely: match why {
                        Always::FreshDep(i) => deps.get(i).is_some_and(|d| {
                            fresh_here(&ctxs[&comp], comp_result, d, &comp_result.render_cfg)
                        }),
                        _ => why.certain(),
                    },
                    through: BTreeSet::new(),
                }),
                None => None,
            };
            facts.push(EffectFacts {
                comp,
                comp_result,
                body_cfg,
                effect_label: *label,
                always,
                deps,
                triggers,
                exact_local,
                versioned,
                props: comp_result.effect_props.contains(label),
                providers: comp_result
                    .effect_providers
                    .get(label)
                    .map(|p| p.iter().copied().collect())
                    .unwrap_or_default(),
                writes,
            });
        }
    }

    // A slot some other component also writes: its guards live in bodies
    // this component's env cannot read, so it is never killed.
    let foreign: HashSet<QualifiedSlot> = all_sites
        .iter()
        .map(|s| node_of(s.comp, s.row))
        .zip(all_sites.iter())
        .filter(|(node, s)| node.0 != s.comp)
        .map(|(node, _)| node)
        .collect();
    let by_comp: HashMap<ComponentId, Vec<usize>> =
        all_sites
            .iter()
            .enumerate()
            .fold(HashMap::new(), |mut m, (i, s)| {
                m.entry(s.comp).or_default().push(i);
                m
            });
    /// [`allocated_every_run`] for `e`, read in `body` of the component of
    /// `ctx`: a render binding holds no reference where the converged
    /// render env, at its statement, says it holds none.
    fn fresh_here<'c>(
        ctx: &'c CompCtx<'c>,
        comp: &'c AnalysisResult<StateValue>,
        e: &'c Expr,
        body: &'c CFG,
    ) -> bool {
        let envs = SiteEnvs::of(comp, &ctx.exit);
        let render = &comp.render_cfg;
        let no_reference = |at: (BlockId, usize), rhs: &Expr| {
            envs.eval(WriterRegion::Render, render, Some(at), rhs, &|_| false)
                .holds_no_reference()
        };
        let memos = comp
            .hooks
            .iter()
            .filter_map(|h| match h {
                HookEntry::Memo {
                    label, body_cfg, ..
                } => Some((*label, Some(body_cfg))),
                HookEntry::Callback { label, .. } => Some((*label, None)),
                _ => None,
            })
            .filter_map(|(l, b)| ctx.facts.memo_deps.get(&l).map(|d| (l, (b, *d))))
            .collect();
        Allocated {
            render,
            elsewhere: &ctx.scopes,
            mutated: &ctx.facts.mutated,
            memos,
            no_reference: &no_reference,
        }
        .fresh(e, body, 8)
    }
    fn invariance_of<'c>(ctx: &'c CompCtx<'_>, store_moves: bool) -> Invariance<'c> {
        ctx.facts.invariance(store_moves)
    }
    /// Does every element that mounts `c` keep it mounted across the loop,
    /// and is its parent kept mounted in turn (#213)? An element keeps its
    /// child when it sits outside any closure, under guards that hold still
    /// in the parent, with no `key` or one that holds. A component no
    /// element mounts is a root and stays — `memo` starts with every one an
    /// element the tree does not place may mount ([`mounted_unplaced`]),
    /// which does not; one the table cannot place, or one met again while
    /// its own answer is pending (a component that renders an ancestor of
    /// itself), fails closed.
    fn stays(
        c: ComponentId,
        tree: &ComponentTree<'_>,
        result: &ProgramAnalysisResult,
        ctxs: &HashMap<ComponentId, CompCtx<'_>>,
        store_moves: bool,
        memo: &mut HashMap<ComponentId, bool>,
    ) -> bool {
        if let Some(&s) = memo.get(&c) {
            return s;
        }
        memo.insert(c, false);
        let s = result.component_table.origin(c).is_some()
            && tree.get(&c).is_none_or(|els| {
                els.iter().all(|e| {
                    let ctx = &ctxs[&e.parent];
                    let invariance = invariance_of(ctx, store_moves);
                    !e.closure
                        && e.held
                            .iter()
                            .all(|x| invariance.holds(x, &ctx.facts.render_lets, ctx.props_hold))
                        && stays(e.parent, tree, result, ctxs, store_moves, memo)
                })
            });
        memo.insert(c, s);
        s
    }
    fn site_of<'a>(s: &SiteRef<'a>, convergent: bool) -> WriteSite<'a> {
        WriteSite {
            component: s.comp,
            cfg: s.cfg,
            slot: node_of(s.comp, s.row),
            guard_block: s.row.guard_block,
            block: s.row.block,
            bounded: s.row.phase != WriterPhase::Unknown,
            convergent,
            value: &s.row.written.value,
            expr: s.row.written.stored_expr(),
        }
    }
    /// Does every write of `slot` the automatic loop runs move it one way by
    /// a constant (`s + 1`, `s - 2`, `p => p + 1`), and store a value in a
    /// finite interval where it runs? A strictly monotone sequence in a
    /// bounded set ends, so the slot settles whatever its guards say. A write
    /// from another component is not read: its slot read is a prop.
    fn moves_one_way(
        slot: QualifiedSlot,
        sites: &[SiteRef<'_>],
        ctxs: &HashMap<ComponentId, CompCtx<'_>>,
    ) -> bool {
        // Bounded: what the write stores, read where it runs (under its
        // guards), is a finite interval, and no kind `+` could grow instead
        // (a string concatenates, a reference or an opaque value is
        // anything). Every value after the first write is one of those.
        let bounded = |v: &StateValue| {
            v.num.lo.is_finite()
                && v.num.hi.is_finite()
                && v.str == crate::domains::impls::StrConst::Bottom
                && v.reference == crate::domains::Stability::Bottom
                && !v.other
        };
        let mut way = None;
        for s in sites.iter().filter(|s| node_of(s.comp, s.row) == slot) {
            if !bounded(&s.row.written.value) {
                return false;
            }
            let Some(ctx) = ctxs.get(&s.comp) else {
                return false;
            };
            // A name reads the slot when the render binds it to the read on
            // every path and the write's own body does not rebind it.
            let local = (s.row.region != WriterRegion::Render).then(|| let_bindings(s.cfg));
            let reads_slot = |v: &Var| {
                ctx.must_state_vals.get(v) == Some(&slot.1)
                    && !local.as_ref().is_some_and(|b| b.contains_key(v.as_str()))
            };
            let step = match (s.row.owner, s.row.written.expr.as_ref()) {
                (None, Some(e)) => step_of(e, slot.1, &reads_slot),
                _ => None,
            };
            match (step, way) {
                (None, _) => return false,
                (Some(d), None) => way = Some(d),
                (Some(d), Some(w)) if d != w => return false,
                _ => {}
            }
        }
        return way.is_some();

        /// `+1` / `-1` when `e` adds to / subtracts from `label`'s read a
        /// positive constant, directly or as an updater's only return.
        fn step_of(e: &Expr, label: HookLabel, reads_slot: &dyn Fn(&Var) -> bool) -> Option<i8> {
            let positive = |e: &Expr| match e.peel_ts() {
                Expr::Lit(crate::ir::expr::Prim::Int(n)) => *n > 0,
                Expr::Lit(crate::ir::expr::Prim::Float(f)) => f.is_finite() && *f > 0.0,
                _ => false,
            };
            let step = |e: &Expr, is_read: &dyn Fn(&Expr) -> bool| match e.peel_ts() {
                Expr::BinOp {
                    op: crate::ir::expr::BinOp::Add,
                    lhs,
                    rhs,
                } if (is_read(lhs) && positive(rhs)) || (positive(lhs) && is_read(rhs)) => Some(1),
                Expr::BinOp {
                    op: crate::ir::expr::BinOp::Sub,
                    lhs,
                    rhs,
                } if is_read(lhs) && positive(rhs) => Some(-1),
                _ => None,
            };
            match e.peel_ts() {
                Expr::FnLit {
                    params, body_cfg, ..
                } => {
                    let [_] = params.as_slice() else {
                        return None;
                    };
                    let mut returns = body_cfg.blocks.values().filter_map(|b| match &b.term {
                        Terminator::Return(r, _) => Some(r),
                        _ => None,
                    });
                    let (Some(r), None) = (returns.next(), returns.next()) else {
                        return None;
                    };
                    // The parameter as React hands it: one the body rebinds
                    // holds another value at the return (#214).
                    let nested = nested_bodies(body_cfg);
                    step(r, &|x| {
                        must_param(x, body_cfg, &nested, params, &|_| false) == Some(0)
                    })
                }
                other => step(other, &|x| match x.peel_ts() {
                    Expr::StateVal(l) => *l == label,
                    Expr::Var(v) => reads_slot(v),
                    _ => false,
                }),
            }
        }
    }
    /// Can the loop re-run the body `s` sits in? A render or memo body, an
    /// effect that re-runs after every render, one with a slot among its
    /// triggers or with props a loop moves (#207), or a mount-only effect of
    /// a component the loop may remount. An effect whose deps no slot moves
    /// re-runs only when something outside the loop changes.
    fn reruns_in_loop(
        s: &SiteRef<'_>,
        result: &ProgramAnalysisResult,
        props_in: &HashMap<ComponentId, Vec<QualifiedSlot>>,
        kept_mounted: &HashMap<ComponentId, bool>,
        store_written: bool,
    ) -> bool {
        let WriterRegion::Effect(l) = s.row.region else {
            return true;
        };
        let Some(r) = result.components.get(&s.comp) else {
            return true;
        };
        match r.rerun(l) {
            Some(Rerun::Always(_)) => true,
            Some(Rerun::MountOnly) => kept_mounted.get(&s.comp) != Some(&true),
            Some(Rerun::OnSlots) | None => {
                triggers_of(&r.effect_triggers, l).any(|t| store_written || t.slot != STORE_SLOT)
                    || (r.effect_props.contains(&l)
                        && props_in.get(&s.comp).is_none_or(|p| !p.is_empty()))
                    || r.effect_providers.get(&l).is_some_and(|by| {
                        by.iter()
                            .any(|p| props_in.get(p).is_none_or(|i| !i.is_empty()))
                    })
            }
        }
    }
    let invariance_of = |ctx| invariance_of(ctx, store_moves);

    // The sites that fire at most once in the automatic loop, by least
    // fixpoint (module doc). Monotone — a proven site only removes
    // revivers from the others — so the result does not depend on the
    // order the components are visited in.
    let mut convergent = vec![false; all_sites.len()];
    loop {
        let mut changed = false;
        for (comp, idxs) in &by_comp {
            let ctx = &ctxs[comp];
            let invariance = invariance_of(ctx);
            let mut evaluator = result.components[comp].evaluator();
            let mut eval = |e: &Expr| evaluator.at(&ctx.exit, e);
            let peers: Vec<WriteSite> = idxs
                .iter()
                .map(|&j| site_of(&all_sites[j], convergent[j]))
                .collect();
            for (k, &j) in idxs.iter().enumerate() {
                if convergent[j] || all_sites[j].row.owner.is_some() {
                    continue;
                }
                if converges_under_all_writes(
                    &peers,
                    k,
                    peers[k].value,
                    &foreign,
                    &ctx.slot_paths,
                    &ctx.members,
                    &invariance,
                    ctx.props_hold,
                    &ctx.exit,
                    &mut eval,
                ) {
                    convergent[j] = true;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }

    // Deduplicate on (from, to, component, effect): keep the strongest, and
    // among equals the earliest write site, so the row a reader anchors on
    // does not depend on relation order.
    let mut best: HashMap<(QualifiedSlot, QualifiedSlot, ComponentId, Carrier), ChurnEdge> =
        HashMap::new();
    let mut one_way: HashMap<QualifiedSlot, bool> = HashMap::new();
    // The slots some write may restore within a batch (#188): React re-renders
    // on the batch's last value, and nothing here orders the writes of one
    // batch — two effects, a layout effect and the passive effects flushed
    // before its re-render, a mount-only effect, a callback prop a child
    // calls, which is a `Handler` row — so a fresh write proves a change only
    // when every write of its slot is fresh. Fresh at every call means a new
    // reference (`Change::Must`) its body allocates at every run: a prop the
    // parent allocates is new at the parent's renders, and `setS(p)` stores
    // the same `p` again when the component re-renders alone (#309). A row
    // with no expression is an updater or reducer whose every return
    // allocates, or an argument read in a body the region's env does not
    // hold (#310), whose value then is no input's only where it allocates.
    let mut restorable: HashSet<QualifiedSlot> = HashSet::new();
    for (&comp, r) in &result.components {
        for w in &r.slot_writers {
            let body = match w.region {
                WriterRegion::Render => Some(&r.render_cfg),
                WriterRegion::Effect(l)
                | WriterRegion::Memo(l)
                | WriterRegion::Callback(l)
                | WriterRegion::Handler(l) => r
                    .hooks
                    .iter()
                    .find(|h| h.label() == l)
                    .and_then(HookEntry::body_cfg),
            };
            let fresh = w.written.change == Change::Must
                && body.is_some_and(|b| {
                    w.written
                        .expr
                        .as_ref()
                        .is_none_or(|e| fresh_here(&ctxs[&comp], r, e, b))
                });
            if !fresh {
                restorable.insert(node_of(comp, w));
            }
        }
    }
    // A write that cannot change its slot closes no edge: it stores the
    // slot's own content, or its slot never leaves its initial value (#223).
    let keeps = initial_only_slots(result);
    let never = |comp: ComponentId, w: &SlotWriter| {
        w.written.change == Change::Never || keeps.contains(&node_of(comp, w))
    };
    let stepping = stepping_slots(result);
    for f in &facts {
        let ctx = &ctxs[&f.comp];
        let invariance = invariance_of(ctx);
        let mut evaluator = f.comp_result.evaluator();
        let mut eval = |e: &Expr| evaluator.at(&ctx.exit, e);
        let idxs = by_comp.get(&f.comp).map_or(&[][..], Vec::as_slice);
        let peers: Vec<WriteSite> = idxs
            .iter()
            .map(|&j| site_of(&all_sites[j], convergent[j]))
            .collect();
        for w in &f.writes {
            if never(f.comp, w) {
                continue;
            }
            let node = node_of(f.comp, w);
            // Can another write the loop runs move the slot away from what
            // this one leaves in it, again and again? An identity cannot, nor
            // a write of the same single value this one stores, nor a site
            // proven to fire at most once, nor an effect nothing in the loop
            // re-runs — no slot among its triggers, the graph's own reading:
            // such an effect has no edge into it either.
            let moved = all_sites
                .iter()
                .enumerate()
                .filter(|(j, s)| {
                    node_of(s.comp, s.row) == node
                        && !std::ptr::eq(s.row, *w)
                        && !convergent[*j]
                        && reruns_in_loop(s, result, &props_in, &kept_mounted, store_written)
                })
                .any(|(_, s)| match s.row.written.change {
                    Change::Never => false,
                    Change::Once => {
                        w.written.change != Change::Once || s.row.written.value != w.written.value
                    }
                    Change::May | Change::Must => true,
                });
            // One value known in advance changes the slot once, unless
            // another write keeps moving it away.
            if w.written.change == Change::Once && !moved {
                continue;
            }
            // Convergence proof: once a written value sits in the slot, do the
            // dominating guards kill this write — under its own write and
            // under every other site's? Edges claim churn, so the own write is
            // read as the part of its value that churns: its reference
            // (truthy and non-nullish) and its unbounded primitives; another
            // site's write revives with whatever it stores, `null` included.
            // A single value another write moves away is stored again whole.
            let own_value = if w.written.change == Change::Once {
                w.written.value.clone()
            } else {
                churning_part(&w.written.value)
            };
            let k = idxs
                .iter()
                .position(|&j| std::ptr::eq(all_sites[j].row, *w))
                .expect("every effect write is a site");
            let killed = convergent[idxs[k]]
                || *one_way
                    .entry(node)
                    .or_insert_with(|| moves_one_way(node, &all_sites, &ctxs))
                || converges_under_all_writes(
                    &peers,
                    k,
                    &own_value,
                    &foreign,
                    &ctx.slot_paths,
                    &ctx.members,
                    &invariance,
                    ctx.props_hold,
                    &ctx.exit,
                    &mut eval,
                );
            // What the write may depend on: it changes the slot only when one
            // of those moved since it last ran. `None` — a new reference, an
            // updater, an opaque value — may change it whatever moved, and so
            // does a write that reads its own slot, which its last run moved,
            // or a slot another write moves away.
            let reads = match (w.written.stored_expr(), w.written.change) {
                _ if moved => None,
                (Some(e), Change::May) => {
                    let r = &f.comp_result;
                    invariance.reads(e, f.body_cfg, &r.render_cfg, &|v| {
                        v == r.param || r.module_consts.contains_key(v)
                    })
                }
                _ => None,
            }
            .filter(|r| !(node.0 == f.comp && r.slots.contains(&node.1)))
            // A call over the reads is a function of them only when the
            // value it stores cannot differ on them (#218, #224).
            .filter(|r| {
                !r.call
                    || !call_may_differ(
                        &w.written.value,
                        |(c, l)| {
                            if c == f.comp {
                                r.slots.contains(&l)
                            } else {
                                r.props
                            }
                        },
                        r.impure,
                    )
            });
            let reads_slot = |x: QualifiedSlot| match &reads {
                None => true,
                Some(r) if x.0 == f.comp => r.slots.contains(&x.1),
                // `reads` fails on a held value while the store moves, so a
                // write it reads does not read the store.
                Some(_) if x == STORE_SLOT => false,
                Some(r) => r.props,
            };
            let fresh_blocks: HashSet<BlockId> = f
                .writes
                .iter()
                .filter(|o| node_of(f.comp, o) == node && o.written.change == Change::Must)
                .filter_map(|o| o.block)
                .collect();
            // A write changes its slot at every call when it stores a new
            // reference, and so does every other write of the slot, or when
            // every write of the slot steps it one way from a bounded start
            // (#144, #280): this effect's steps then cover every path of it.
            let changes = if stepping.contains(&node) {
                let step_blocks: HashSet<BlockId> = f
                    .writes
                    .iter()
                    .filter(|o| node_of(f.comp, o) == node && o.written.step.is_some())
                    .filter_map(|o| o.block)
                    .collect();
                w.written.step.is_some()
                    && w.block.is_some()
                    && on_all_paths(f.body_cfg, &step_blocks)
            } else {
                w.written.change == Change::Must
                    && w.block.is_some()
                    && on_all_paths(f.body_cfg, &fresh_blocks)
                    && !restorable.contains(&node)
            };
            // The re-render a loop needs happens only if its component is
            // still mounted: an ancestor whose guard or key moves may unmount
            // it in the very batch that should re-run it.
            let must_write = changes && kept_mounted[&f.comp];
            let strength = if must_write {
                EdgeStrength::Must
            } else {
                EdgeStrength::May
            };
            let steps = must_write && stepping.contains(&node);
            // What stopped the proof that the write settles, for the row.
            let write = (!must_write).then(|| {
                if w.writes_store() && w.phase != WriterPhase::Unknown {
                    Obstacle::Store
                } else if w.listener {
                    Obstacle::Listener
                } else if w.phase == WriterPhase::Unknown {
                    Obstacle::Handed(w.handover)
                } else if matches!(w.phase, WriterPhase::Deferred | WriterPhase::Cleanup) {
                    Obstacle::Later
                } else if changes {
                    Obstacle::Unmounted
                } else if moved {
                    Obstacle::Moved
                } else if w.written.change == Change::Must {
                    Obstacle::Fresh
                } else {
                    Obstacle::Value
                }
            });

            let mut push = |from: QualifiedSlot,
                            strength: EdgeStrength,
                            self_slot: bool,
                            always: Option<&EveryRender>,
                            reruns: Trigger| {
                insert_edge(
                    &mut best,
                    ChurnEdge {
                        from,
                        to: node,
                        strength,
                        component: f.comp,
                        carrier: Carrier::Effect(f.effect_label),
                        write_span: w.span,
                        always: always.cloned(),
                        self_slot,
                        stepping: steps && strength == EdgeStrength::Must,
                        why: EdgeWhy { reruns, write },
                    },
                );
            };

            if killed {
                continue;
            }
            // The props node's edges into this write (#207): a write that
            // reads a prop, or anything, changes when `P_c` moves. Where no
            // edge enters `P_c` — a root, or a component rendered through a
            // value the tree cannot place — the write's own slot stands in
            // for it, a self-edge, as before the node existed. The store
            // entering it is no slot of an ancestor: the stand-in stays.
            let p_in = &props_in[&f.comp];
            let no_slot_in = p_in.iter().all(|s| *s == STORE_SLOT);
            let reads_props = reads.as_ref().is_none_or(|r| r.props);
            let from_props: &[QualifiedSlot] = if reads_props { p_in } else { &[] };
            // The props nodes of the components building a provider of a
            // context a dep reads (#423): what the write reads of the
            // context is no prop of its own component, so it stays.
            let from_providers: Vec<QualifiedSlot> = f
                .providers
                .iter()
                .filter_map(|p| props_in.get(p))
                .flatten()
                .copied()
                .collect();
            // An effect that re-runs after every render: a change of anything
            // the write reads re-runs it (a handler row was dropped above), so
            // each slot it reads is an edge into its own, and a write that
            // reads everything re-triggers itself, whichever turn it runs on.
            let every_render: Vec<QualifiedSlot> = match &reads {
                Some(r) => {
                    let props = (r.props && no_slot_in).then_some(node);
                    r.slots.iter().map(|&l| (f.comp, l)).chain(props).collect()
                }
                None => vec![node],
            };
            // A certain re-run reads every row already.
            let always = f.always.as_ref();
            if always.is_some_and(|a| a.surely) {
                for &x in &every_render {
                    push(x, strength, false, always, Trigger::EveryRender);
                }
                for &x in from_props {
                    push(x, EdgeStrength::May, false, always, Trigger::EveryRender);
                }
                continue;
            }
            let retrigger = || write_can_retrigger(f, &ctx.must_state_vals, w);
            for &l in &f.exact_local {
                let x: QualifiedSlot = (f.comp, l);
                let self_slot = x == node;
                let dropped = !reads_slot(x) || (self_slot && !retrigger());
                if !dropped {
                    push(x, strength, self_slot, None, Trigger::Dep);
                }
            }
            for &x in &f.versioned {
                if f.exact_local.contains(&x.1) && x.0 == f.comp {
                    continue; // already pushed as exact
                }
                let self_slot = x == node && x.0 == f.comp;
                let dropped = !reads_slot(x) || (self_slot && !retrigger());
                if !dropped {
                    push(x, EdgeStrength::May, self_slot, None, Trigger::Versioned);
                }
            }
            // A dep the props move: `P_c` is a trigger.
            if f.props {
                for &x in from_props {
                    push(x, EdgeStrength::May, false, None, Trigger::Props);
                }
            }
            for &x in &from_providers {
                push(x, EdgeStrength::May, false, None, Trigger::Props);
            }
            // A re-run that is only possible adds May edges beside the rows'
            // own, which keep their partition on a tie (pushed first).
            if always.is_some_and(|a| !a.surely) {
                for &x in every_render.iter().chain(from_props) {
                    push(x, EdgeStrength::May, false, always, Trigger::EveryRender);
                }
            }
            // The reads-kill says a re-run stores what the last run stored,
            // which holds only if nothing the write reads moved in between. A
            // read that is no trigger moves without re-running the effect,
            // and the next re-run a trigger causes stores its new value: the
            // write's edges come from what it reads, trigger or not (#204),
            // the props node included.
            if let Some(r) = &reads
                && (!f.triggers.is_empty() || f.props || !from_providers.is_empty())
            {
                for &l in &r.slots {
                    push((f.comp, l), EdgeStrength::May, false, None, Trigger::Read);
                }
                for &x in from_props {
                    push(x, EdgeStrength::May, false, None, Trigger::Read);
                }
            }
        }
    }

    // A component that defers a value that may be new at each render
    // (`useDeferredValue({ … })`): the render React starts for a write of
    // one of its slots schedules the deferred one, which commits, though the
    // write stored what the slot held (#558, updateDeferredValueImpl l.9228
    // of react-dom 19.3.1). Only a write React drops before any render, of a
    // component whose state never moved, starts none, and only a guard stops
    // the others. The commit re-runs the effects that run after every render
    // and those a prop re-runs; a dep on a slot did not move.
    let deferring: HashSet<ComponentId> = result
        .components
        .iter()
        .filter(|(c, r)| {
            r.deferred
                .iter()
                .any(|v| ctxs[c].exit.lookup(v).may_be_new_reference())
        })
        .map(|(&c, _)| c)
        .collect();
    let moving: HashSet<ComponentId> = result
        .components
        .iter()
        .flat_map(|(&c, r)| r.slot_writers.iter().map(move |w| node_of(c, w)))
        .filter(|slot| !keeps.contains(slot))
        .map(|slot| slot.0)
        .collect();
    for f in &facts {
        for w in &f.writes {
            let node = node_of(f.comp, w);
            let stops = all_sites
                .iter()
                .zip(&convergent)
                .any(|(s, &c)| c && std::ptr::eq(s.row, *w));
            if stops || !deferring.contains(&node.0) || !moving.contains(&node.0) {
                continue;
            }
            let reruns = match &f.always {
                Some(_) => Trigger::EveryRender,
                None if f.props || !f.providers.is_empty() => Trigger::Props,
                None => continue,
            };
            insert_edge(
                &mut best,
                ChurnEdge {
                    from: node,
                    to: node,
                    strength: EdgeStrength::May,
                    component: f.comp,
                    carrier: Carrier::Effect(f.effect_label),
                    write_span: w.span,
                    always: f.always.clone(),
                    self_slot: false,
                    stepping: false,
                    why: EdgeWhy {
                        reruns,
                        write: Some(Obstacle::Deferred),
                    },
                },
            );
        }
    }

    // Mount edges `P_c → y` (#207): a component the loop may remount runs
    // every effect again at each mount, its mount-only ones included, and
    // its fresh instance's writes are bounded by no certificate of the old
    // one — only an identity changes nothing.
    for (&comp, r) in &result.components {
        if kept_mounted[&comp] {
            continue;
        }
        for w in r.slot_writers.iter().filter(|w| {
            matches!(w.region, WriterRegion::Effect(_))
                && w.phase != WriterPhase::Handler
                && !never(comp, w)
        }) {
            let WriterRegion::Effect(effect_label) = w.region else {
                continue;
            };
            for &from in &props_in[&comp] {
                insert_edge(
                    &mut best,
                    ChurnEdge {
                        from,
                        to: node_of(comp, w),
                        strength: EdgeStrength::May,
                        component: comp,
                        carrier: Carrier::Effect(effect_label),
                        write_span: w.span,
                        always: None,
                        self_slot: false,
                        stepping: false,
                        why: EdgeWhy {
                            reruns: Trigger::Mount,
                            write: None,
                        },
                    },
                );
            }
        }
    }

    // Render-carried edges (ADR-046): a render or memo body that writes the
    // store runs again whenever its component re-renders, so a change of any
    // of its slots or of its props may write the store. The store's own
    // change re-running a render that writes it is a loop without an effect,
    // outside the graph like `setter-in-render`'s (`docs/limitations.md`).
    for (&comp, r) in &result.components {
        let Some(w) = r
            .slot_writers
            .iter()
            .filter(|w| {
                w.writes_store()
                    && matches!(w.region, WriterRegion::Render | WriterRegion::Memo(_))
                    && w.phase != WriterPhase::Handler
            })
            .min_by_key(|w| pos(w.span))
        else {
            continue;
        };
        let slots = r.state_store.labels().into_iter().map(|l| (comp, l));
        for from in slots.chain(props_in[&comp].iter().copied()) {
            if from == STORE_SLOT {
                continue;
            }
            insert_edge(
                &mut best,
                ChurnEdge {
                    from,
                    to: STORE_SLOT,
                    strength: EdgeStrength::May,
                    component: comp,
                    carrier: Carrier::Render,
                    write_span: w.span,
                    always: None,
                    self_slot: false,
                    stepping: false,
                    why: EdgeWhy {
                        reruns: Trigger::Render,
                        write: Some(Obstacle::Store),
                    },
                },
            );
        }
    }

    let mut edges: Vec<ChurnEdge> = best.into_values().collect();
    edges.sort_by(|a, b| {
        (&a.component, a.carrier, &a.from, &a.to).cmp(&(&b.component, b.carrier, &b.from, &b.to))
    });
    return edges;

    /// A position to rank spans by; a spanless site ranks last.
    fn pos(s: Option<SourceRange>) -> (u32, u32) {
        s.map_or((u32::MAX, u32::MAX), |r| r.pos_key())
    }

    /// Keep, per (from, to, component, carrier), the strongest edge, and
    /// among equals the earliest write site.
    fn insert_edge(
        best: &mut HashMap<(QualifiedSlot, QualifiedSlot, ComponentId, Carrier), ChurnEdge>,
        edge: ChurnEdge,
    ) {
        let key = (edge.from, edge.to, edge.component, edge.carrier);
        best.entry(key)
            .and_modify(|e| {
                if (edge.strength, std::cmp::Reverse(pos(edge.write_span)))
                    > (e.strength, std::cmp::Reverse(pos(e.write_span)))
                {
                    *e = edge.clone();
                }
            })
            .or_insert(edge);
    }

    /// Can a write of `w` into its own slot change any dep of this effect?
    /// (#90)
    fn write_can_retrigger(
        f: &EffectFacts<'_>,
        state_vals: &HashMap<Var, HookLabel>,
        w: &SlotWriter,
    ) -> bool {
        can_retrigger(
            f.deps,
            &f.triggers,
            f.comp,
            w.slot,
            state_vals,
            w.written.expr.as_ref(),
        )
    }
}

/// Find churn cycles: first in the must-only subgraph (all-must cycles),
/// then through slots alone, then through the store (ADR-046), skipping
/// regions already reported. A cycle through slots is searched without the
/// store's edges, so a store edge never changes the cycle a slot loop is
/// reported with. Self-slot edges are the other arm's and never enter the
/// search.
pub fn find_cycles(edges: &[ChurnEdge]) -> Vec<ChurnCycle> {
    let touches_store = |i: usize| edges[i].from == STORE_SLOT || edges[i].to == STORE_SLOT;
    let must_idx: Vec<usize> = (0..edges.len())
        .filter(|&i| !edges[i].self_slot && edges[i].strength == EdgeStrength::Must)
        .collect();
    let all_idx: Vec<usize> = (0..edges.len()).filter(|&i| !edges[i].self_slot).collect();
    let slot_idx: Vec<usize> = all_idx
        .iter()
        .copied()
        .filter(|&i| !touches_store(i))
        .collect();

    let mut cycles = Vec::new();
    let mut covered_nodes: HashSet<QualifiedSlot> = HashSet::new();

    for cyc in cycles_in(edges, &must_idx) {
        for &i in &cyc {
            covered_nodes.insert(edges[i].from);
            covered_nodes.insert(edges[i].to);
        }
        cycles.push(make_cycle(edges, cyc, true));
    }
    let store_cycles = if slot_idx.len() < all_idx.len() {
        cycles_in(edges, &all_idx)
            .into_iter()
            .filter(|cyc| cyc.iter().any(|&i| touches_store(i)))
            .collect()
    } else {
        Vec::new()
    };
    for cyc in cycles_in(edges, &slot_idx).into_iter().chain(store_cycles) {
        // A node already inside an all-must cycle: the Error already flags
        // that loop region — don't re-report a weaker overlapping cycle.
        if cyc.iter().any(|&i| {
            covered_nodes.contains(&edges[i].from) || covered_nodes.contains(&edges[i].to)
        }) {
            continue;
        }
        cycles.push(make_cycle(edges, cyc, false));
    }
    cycles
}

fn make_cycle(edges: &[ChurnEdge], edge_idx: Vec<usize>, all_must: bool) -> ChurnCycle {
    let mut comps: HashSet<ComponentId> = HashSet::new();
    for &i in &edge_idx {
        comps.insert(edges[i].from.0);
        comps.insert(edges[i].to.0);
        comps.insert(edges[i].component);
    }
    // The store is no component: a store loop inside one component is that
    // component's loop.
    let store = comps.remove(&ComponentId::STORE);
    debug_assert!(!(store && all_must), "an edge into the store is a may-edge");
    ChurnCycle {
        all_must,
        cross_component: comps.len() > 1,
        store,
        edge_idx,
    }
}

/// One simple cycle per cyclic SCC of the subgraph `subset`, as edge indices
/// in cycle order.
fn cycles_in(edges: &[ChurnEdge], subset: &[usize]) -> Vec<Vec<usize>> {
    // Node table (sorted for determinism).
    let mut nodes: Vec<&QualifiedSlot> = subset
        .iter()
        .flat_map(|&i| [&edges[i].from, &edges[i].to])
        .collect();
    nodes.sort();
    nodes.dedup();
    let node_id: HashMap<&QualifiedSlot, usize> =
        nodes.iter().enumerate().map(|(i, n)| (*n, i)).collect();
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()]; // node → edge indices
    for &e in subset {
        adj[node_id[&edges[e].from]].push(e);
    }

    let sccs = tarjan_sccs(nodes.len(), &adj, edges, &node_id);

    let mut out = Vec::new();
    for scc in sccs {
        let scc_set: HashSet<usize> = scc.iter().copied().collect();
        let is_cyclic = scc.len() >= 2
            || scc
                .iter()
                .any(|&n| adj[n].iter().any(|&e| node_id[&edges[e].to] == n));
        if !is_cyclic {
            continue;
        }
        let start = *scc.iter().min().unwrap();
        let mut found: Vec<Vec<usize>> = find_cycle_from(start, &adj, &scc_set, edges, &node_id)
            .into_iter()
            .collect();
        // Every edge inside the component lies on a cycle — its head reaches
        // its tail — so every effect carrying one is on a loop: one the first
        // cycle misses gets its own, the edge and the way back (#263).
        let mut carried: HashSet<(ComponentId, Carrier)> = found
            .iter()
            .flatten()
            .map(|&e| (edges[e].component, edges[e].carrier))
            .collect();
        let mut inner: Vec<usize> = scc
            .iter()
            .flat_map(|&n| adj[n].iter().copied())
            .filter(|&e| scc_set.contains(&node_id[&edges[e].to]))
            .collect();
        inner.sort_unstable();
        for e in inner {
            if !carried.insert((edges[e].component, edges[e].carrier)) {
                continue;
            }
            let (from, to) = (node_id[&edges[e].from], node_id[&edges[e].to]);
            if let Some(back) = path_within(to, from, &adj, &scc_set, edges, &node_id) {
                let cycle: Vec<usize> = std::iter::once(e).chain(back).collect();
                carried.extend(
                    cycle
                        .iter()
                        .map(|&i| (edges[i].component, edges[i].carrier)),
                );
                found.push(cycle);
            }
        }
        out.extend(found);
    }
    out
}

/// The edges of a shortest path from node `from` to node `to` inside `scc`,
/// empty when they are the same node.
fn path_within(
    from: usize,
    to: usize,
    adj: &[Vec<usize>],
    scc: &HashSet<usize>,
    edges: &[ChurnEdge],
    node_id: &HashMap<&QualifiedSlot, usize>,
) -> Option<Vec<usize>> {
    let mut via: HashMap<usize, usize> = HashMap::new(); // node → edge into it
    let mut queue = std::collections::VecDeque::from([from]);
    let mut seen = HashSet::from([from]);
    while let Some(n) = queue.pop_front() {
        if n == to {
            let mut path = Vec::new();
            let mut at = n;
            while at != from {
                let e = via[&at];
                path.push(e);
                at = node_id[&edges[e].from];
            }
            path.reverse();
            return Some(path);
        }
        for &e in &adj[n] {
            let w = node_id[&edges[e].to];
            if scc.contains(&w) && seen.insert(w) {
                via.insert(w, e);
                queue.push_back(w);
            }
        }
    }
    None
}

/// Tarjan strongly-connected components (recursive; graphs are tiny).
fn tarjan_sccs(
    n: usize,
    adj: &[Vec<usize>],
    edges: &[ChurnEdge],
    node_id: &HashMap<&QualifiedSlot, usize>,
) -> Vec<Vec<usize>> {
    struct St<'a> {
        adj: &'a [Vec<usize>],
        edges: &'a [ChurnEdge],
        node_id: &'a HashMap<&'a QualifiedSlot, usize>,
        index: usize,
        indices: Vec<Option<usize>>,
        lowlink: Vec<usize>,
        on_stack: Vec<bool>,
        stack: Vec<usize>,
        sccs: Vec<Vec<usize>>,
    }
    fn strongconnect(v: usize, st: &mut St) {
        st.indices[v] = Some(st.index);
        st.lowlink[v] = st.index;
        st.index += 1;
        st.stack.push(v);
        st.on_stack[v] = true;
        for &e in &st.adj[v] {
            let w = st.node_id[&st.edges[e].to];
            if st.indices[w].is_none() {
                strongconnect(w, st);
                st.lowlink[v] = st.lowlink[v].min(st.lowlink[w]);
            } else if st.on_stack[w] {
                st.lowlink[v] = st.lowlink[v].min(st.indices[w].unwrap());
            }
        }
        if st.lowlink[v] == st.indices[v].unwrap() {
            let mut scc = Vec::new();
            loop {
                let w = st.stack.pop().unwrap();
                st.on_stack[w] = false;
                scc.push(w);
                if w == v {
                    break;
                }
            }
            scc.sort_unstable();
            st.sccs.push(scc);
        }
    }
    let mut st = St {
        adj,
        edges,
        node_id,
        index: 0,
        indices: vec![None; n],
        lowlink: vec![0; n],
        on_stack: vec![false; n],
        stack: Vec::new(),
        sccs: Vec::new(),
    };
    for v in 0..n {
        if st.indices[v].is_none() {
            strongconnect(v, &mut st);
        }
    }
    st.sccs
}

/// DFS inside `scc` from `start`, returning the edge path of one simple
/// cycle `start → … → start`. Exists whenever the SCC is cyclic.
fn find_cycle_from(
    start: usize,
    adj: &[Vec<usize>],
    scc: &HashSet<usize>,
    edges: &[ChurnEdge],
    node_id: &HashMap<&QualifiedSlot, usize>,
) -> Option<Vec<usize>> {
    // Iterative DFS with an explicit edge path.
    let mut path: Vec<usize> = Vec::new(); // edge indices
    let mut iters: Vec<std::slice::Iter<usize>> = vec![adj[start].iter()];
    let mut visited: HashSet<usize> = HashSet::from([start]);
    while let Some(it) = iters.last_mut() {
        match it.next() {
            Some(&e) => {
                let w = node_id[&edges[e].to];
                if w == start {
                    path.push(e);
                    return Some(path);
                }
                if scc.contains(&w) && visited.insert(w) {
                    path.push(e);
                    iters.push(adj[w].iter());
                }
            }
            None => {
                iters.pop();
                path.pop();
            }
        }
    }
    None
}

// ── Field-sensitive re-trigger (#90) ─────────────────────────────────────────

/// Can a write of `written_expr` into `label` change any dep of this effect?
///
/// A functional update that spreads its own parameter — `prev => ({ ...prev,
/// slug: f(prev) })` — stores `prev`'s value at every member the literal does
/// not name, so a dep that reads only those members is `Object.is`-equal after
/// the write and cannot re-trigger the effect. Sound by default: a dep this
/// walk cannot place under a preserved member answers `true`.
///
/// `triggers` are the effect's rows of the trigger relation: a dep reacts to
/// `label` when one of its rows names this component's slot.
/// Is a value, read in a body of a component (the render or a hook body), one
/// no input hands it — a reference allocated afresh at each run of that body,
/// never one a prop, a context, a hook's result, a slot or a memo holds? A
/// positive proof, where the failure of [`Invariance::holds`] is none (#309):
/// an object, array or function literal, an element, a builtin call that
/// returns none of its inputs ([`returns_no_input`], an array method off a
/// receiver written as an array, #312), the member a constant
/// names of such a literal; a memo or callback with a dep that is one, so it
/// recomputes at every run, and (a memo) whose every return is one; or a name
/// only its scope binds — no other body binds it — each binding of which is
/// one, or, in the render, holds no reference where it runs (`no_reference`,
/// given its position and right-hand side): a primitive, the `undefined` a
/// default replaces.
struct Allocated<'a> {
    render: &'a CFG,
    /// Every body but the render, with its parameters.
    elsewhere: &'a [(&'a [Var], &'a CFG)],
    /// The names some body writes or mutates: a member of what they hold
    /// may be anything.
    mutated: &'a HashSet<Var>,
    /// Each memo's and callback's body (`None` for a callback, whose value
    /// is the function itself) and exact deps.
    memos: HashMap<HookLabel, (Option<&'a CFG>, &'a [Expr])>,
    no_reference: &'a dyn Fn((BlockId, usize), &Expr) -> bool,
}

impl<'a> Allocated<'a> {
    fn fresh(&self, e: &'a Expr, scope: &'a CFG, depth: usize) -> bool {
        self.allocated(e, scope, depth, true)
    }

    /// [`Self::fresh`]; `unheld`: a render name that holds no reference
    /// where it runs counts, as no input's value. Not for a memo's dep: the
    /// memo recomputes at every run only on a dep that is a new reference at
    /// every run, and a primitive is the same value at each one (#446).
    fn allocated(&self, e: &'a Expr, scope: &'a CFG, depth: usize, unheld: bool) -> bool {
        if depth == 0 {
            return false;
        }
        let next = depth - 1;
        match e.peel_ts() {
            Expr::ObjectLit { .. }
            | Expr::ArrayLit { .. }
            | Expr::FnLit { .. }
            | Expr::NativeElem { .. }
            | Expr::CompApp { .. } => true,
            // A string's `slice` or `concat` is a primitive, no reference.
            Expr::Call { fn_, .. } => !matches!(
                returns_no_input(fn_, &mut |o| self.kind(o, scope, next)),
                None | Some(Kind::Str)
            ),
            Expr::FieldAccess { obj, field } => self.read(obj, field, scope, next, unheld),
            Expr::IndexAccess { arr, idx } => {
                let key = match idx.peel_ts() {
                    Expr::Lit(Prim::Int(i)) => i.to_string(),
                    Expr::Lit(Prim::String(s)) => s.to_string(),
                    _ => return false,
                };
                self.read(arr, &key, scope, next, unheld)
            }
            Expr::MemoVal(l) | Expr::CallbackVal(l) => {
                self.memos.get(l).is_some_and(|(body, deps)| {
                    deps.iter()
                        .any(|d| self.allocated(d, self.render, next, false))
                        && body.is_none_or(|b| self.returns_fresh(b, next))
                })
            }
            Expr::Var(v) => self.bindings(v, scope).is_some_and(|(in_render, rhss)| {
                !rhss.is_empty()
                    && rhss.iter().all(|&(at, rhs, s)| {
                        self.allocated(rhs, s, next, unheld)
                            || (unheld && in_render && (self.no_reference)(at, rhs))
                    })
            }),
            _ => false,
        }
    }

    /// The kind of an array method's receiver `e`, as written (#312): an
    /// array literal, a string literal, a call [`returns_no_input`] reads as
    /// one, a memo every return of which is one, or a name only its scope
    /// binds, every binding of which is one, all of the same kind — but a
    /// `null` or `undefined` one, off which no method returns (the call
    /// throws, or `?.` skips it).
    fn kind(&self, e: &'a Expr, scope: &'a CFG, depth: usize) -> Kind {
        if depth == 0 {
            return Kind::Unknown;
        }
        let next = depth - 1;
        let all = |kinds: &mut dyn Iterator<Item = Kind>| kinds.reduce(Kind::join);
        match e.peel_ts() {
            Expr::ArrayLit { .. } => Kind::Array,
            Expr::Lit(p) => purity::lit(p),
            Expr::Call { fn_, .. } => {
                returns_no_input(fn_, &mut |o| self.kind(o, scope, next)).unwrap_or_default()
            }
            Expr::MemoVal(l) => match self.memos.get(l) {
                Some((Some(body), _)) => {
                    all(&mut body.blocks.values().filter_map(|blk| match &blk.term {
                        Terminator::Return(r, _) => Some(self.kind(r, body, next)),
                        _ => None,
                    }))
                    .unwrap_or_default()
                }
                _ => Kind::Unknown,
            },
            Expr::Var(v) => match self.bindings(v, scope) {
                Some((_, rhss)) => {
                    all(
                        &mut rhss.iter().filter_map(|&(_, rhs, s)| match rhs.peel_ts() {
                            Expr::Lit(Prim::Null | Prim::Unit) => None,
                            _ => Some(self.kind(rhs, s, next)),
                        }),
                    )
                    .unwrap_or_default()
                }
                None => Kind::Unknown,
            },
            _ => Kind::Unknown,
        }
    }

    /// Is the read of a constant `key` of `e` allocated afresh: the member as
    /// written, or a call of the getter it is read through (#321), every
    /// return of which is.
    fn read(&self, e: &'a Expr, key: &str, scope: &'a CFG, depth: usize, unheld: bool) -> bool {
        self.member(e, key, scope, depth)
            .is_some_and(|(m, s)| self.allocated(m, s, depth, unheld))
            || self
                .getter(e, key, scope, depth)
                .is_some_and(|body| self.returns_fresh(body, depth))
    }

    /// Does `body` return, and is every value it returns allocated afresh?
    /// A body that only throws returns nothing to prove.
    fn returns_fresh(&self, body: &'a CFG, depth: usize) -> bool {
        let mut returns = body
            .blocks
            .values()
            .filter_map(|blk| match &blk.term {
                Terminator::Return(r, _) => Some(r),
                _ => None,
            })
            .peekable();
        returns.peek().is_some() && returns.all(|r| self.fresh(r, body, depth))
    }

    /// The body of the getter a constant `key` of `e` is read through, as
    /// written ([`object_getter`]): of an object literal, of a member of one,
    /// or of a name bound once to one that no body mutates.
    fn getter(&self, e: &'a Expr, key: &str, scope: &'a CFG, depth: usize) -> Option<&'a CFG> {
        if depth == 0 {
            return None;
        }
        match e.peel_ts() {
            Expr::ObjectLit { fields, .. } => match object_getter(fields, key)?.peel_ts() {
                Expr::FnLit { body_cfg, .. } => Some(body_cfg),
                _ => None,
            },
            Expr::FieldAccess { obj, field } => {
                let (inner, s) = self.member(obj, field, scope, depth - 1)?;
                self.getter(inner, key, s, depth - 1)
            }
            Expr::Var(v) if !self.mutated.contains(v) => match self.bindings(v, scope)? {
                (_, rhss) if rhss.len() == 1 => {
                    let (_, rhs, s) = rhss[0];
                    self.getter(rhs, key, s, depth - 1)
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// The expression a constant `key` of `e` is, as written in a literal, and
    /// the scope it reads in: a member of an object literal after its last
    /// spread, an element of an array literal with no spread or elision, or
    /// one of a name bound once to such a literal that no body mutates.
    fn member(
        &self,
        e: &'a Expr,
        key: &str,
        scope: &'a CFG,
        depth: usize,
    ) -> Option<(&'a Expr, &'a CFG)> {
        if depth == 0 {
            return None;
        }
        match e.peel_ts() {
            Expr::ObjectLit { fields, .. } => object_member(fields, key).map(|m| (m, scope)),
            Expr::ArrayLit {
                elems,
                arity,
                spread_at,
                ..
            } if spread_at.is_empty() && arity.exact() == Some(elems.len()) => key
                .parse::<usize>()
                .ok()
                .and_then(|i| elems.get(i))
                .map(|m| (m, scope)),
            Expr::FieldAccess { obj, field } => {
                let (inner, s) = self.member(obj, field, scope, depth - 1)?;
                self.member(inner, key, s, depth - 1)
            }
            Expr::Var(v) if !self.mutated.contains(v) => match self.bindings(v, scope)? {
                (_, rhss) if rhss.len() == 1 => {
                    let (_, rhs, s) = rhss[0];
                    self.member(rhs, key, s, depth - 1)
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// Every binding of `v` read in `scope`: whether it resolves in the
    /// render, and each binding's position, right-hand side and scope. `None`
    /// when another body may assign the same `v` — one that assigns it and
    /// neither declares it nor takes it as a parameter, which would make it
    /// its own — or `scope`'s parameter is `v`.
    #[allow(clippy::type_complexity)]
    fn bindings(
        &self,
        v: &str,
        scope: &'a CFG,
    ) -> Option<(bool, Vec<((BlockId, usize), &'a Expr, &'a CFG)>)> {
        let in_render = std::ptr::eq(scope, self.render) || !binds(v, scope);
        let scope = if in_render { self.render } else { scope };
        let stmts = |b: &'a CFG| b.blocks.values().flat_map(|blk| blk.stmts.iter());
        let declares =
            |b: &'a CFG| stmts(b).any(|s| matches!(s, Stmt::Let { var, .. } if var == v));
        let assigns =
            |b: &'a CFG| stmts(b).any(|s| matches!(s, Stmt::Assign { var, .. } if var == v));
        if self.elsewhere.iter().any(|(params, b)| {
            let param = params.iter().any(|p| p == v);
            if std::ptr::eq(*b, scope) {
                param
            } else {
                !param && !declares(b) && assigns(b)
            }
        }) {
            return None;
        }
        let mut out = Vec::new();
        for (&bid, block) in &scope.blocks {
            for (i, stmt) in block.stmts.iter().enumerate() {
                if let Stmt::Let { var, rhs, .. } | Stmt::Assign { var, rhs, .. } = stmt
                    && var == v
                {
                    out.push(((bid, i), rhs, scope));
                }
            }
        }
        Some((in_render, out))
    }
}

fn can_retrigger(
    dep_exprs: &[Expr],
    triggers: &[&EffectTrigger],
    component: ComponentId,
    label: HookLabel,
    state_vals: &HashMap<Var, HookLabel>,
    written_expr: Option<&Expr>,
) -> bool {
    let Some(overwritten) = updater_overwrites(written_expr) else {
        return true;
    };
    for (i, dep) in dep_exprs.iter().enumerate() {
        let reacts = triggers
            .iter()
            .any(|t| t.dep == i && t.slot == (component, label));
        if !reacts {
            continue;
        }
        match slot_member(dep, label, state_vals) {
            Some(m) if !overwritten.contains(&m) => {}
            _ => return true,
        }
    }
    false
}

/// The members a functional update names explicitly, when it provably leaves
/// every other member of its parameter untouched. `None` proves nothing.
fn updater_overwrites(written_expr: Option<&Expr>) -> Option<HashSet<Symbol>> {
    let Some(Expr::FnLit {
        params, body_cfg, ..
    }) = written_expr.map(Expr::peel_ts)
    else {
        return None;
    };
    let [_] = params.as_slice() else {
        return None;
    };
    // The parameter as React hands it: one the body rebinds holds another
    // object at the return (#214).
    let nested = nested_bodies(body_cfg);
    let is_prev = |e: &Expr| must_param(e, body_cfg, &nested, params, &|_| false) == Some(0);
    let mut out = HashSet::new();
    let mut returns = 0usize;
    for block in body_cfg.blocks.values() {
        let crate::ir::cfg::Terminator::Return(e, _) = &block.term else {
            continue;
        };
        returns += 1;
        out.extend(literal_overwrites(e.peel_ts(), &is_prev)?);
    }
    (returns > 0).then_some(out)
}

/// `{ ...prev, a: x }` overwrites `{a}` and preserves every other member;
/// `prev` itself overwrites nothing. Any other shape — a different spread
/// source, a second spread, a key the lowering could not name — proves
/// nothing, because a member it cannot see may be one the deps read.
fn literal_overwrites(e: &Expr, is_prev: &dyn Fn(&Expr) -> bool) -> Option<HashSet<Symbol>> {
    if is_prev(e) {
        return Some(HashSet::new());
    }
    let Expr::ObjectLit { fields, .. } = e else {
        return None;
    };
    let [(spread, src), rest @ ..] = fields.as_slice() else {
        return None;
    };
    if !spread.starts_with(SPREAD_KEY_PREFIX) || !is_prev(src) {
        return None;
    }
    rest.iter()
        .map(|(k, _)| named_key(k).cloned())
        .collect::<Option<HashSet<Symbol>>>()
}

/// A key a `FieldAccess` could actually ask for — every synthetic one (a
/// further spread, a computed key, an accessor) answers `None`.
fn named_key(key: &Symbol) -> Option<&Symbol> {
    (!key.starts_with(SPREAD_KEY_PREFIX) && !key.starts_with('[')).then_some(key)
}

/// The first member a dep reads off state slot `label`: `data.name.first`
/// answers `name`. `None` when the dep is not a plain member chain on that
/// slot — the bare slot included, since every fresh write changes it.
/// `state_vals` must be the must-alias map: a dep rooted at a name the slot's
/// read is bound to on one arm only reads something else on the other (#222).
fn slot_member(
    dep: &Expr,
    label: HookLabel,
    state_vals: &HashMap<Var, HookLabel>,
) -> Option<Symbol> {
    let mut cur = dep.peel_ts();
    let mut first = None;
    while let Expr::FieldAccess { obj, field } = cur {
        first = Some(named_key(field)?.clone());
        cur = obj.peel_ts();
    }
    let rooted = match cur {
        Expr::StateVal(l) => *l == label,
        Expr::Var(v) => state_vals.get(v) == Some(&label),
        _ => false,
    };
    rooted.then_some(first).flatten()
}
