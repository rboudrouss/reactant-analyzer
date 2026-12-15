//! React contexts only the program reads and provides (#28).
//!
//! A context a module binds at its top level to React's `createContext`, and
//! that the run's files use only through React — the first argument of
//! React's `useContext`, the type of a JSX element (`<X.Provider>`, `<X>`),
//! a write of its `displayName` — is *closed*: no code but the program's
//! reads or provides it ([`ProgramContexts`], decided by the resolver). What
//! a read returns is then its default or the `value` some provider element
//! of it is given, so one cell per context, the join of the default and of
//! every provider's `value`, holds every read. React calls nothing of
//! `value` and reads nothing of it: a provider only mounts its children.
//!
//! The cell is filled before the program is analysed ([`ContextCells`]),
//! from an analysis of each component that writes a provider element of a
//! closed context under no input at all — any props, any context read, every
//! child unseen — which covers every analysis of it the program runs: the
//! values it sees cover every value a provider is rendered with. A provider
//! element of the context it does not evaluate leaves the context open, read
//! as before (fail closed).
//!
//! A consumer reads the cell as a value computed in another component: a
//! reference a provider's render allocates is new when that provider
//! renders, not when the consumer does, which nothing here bounds
//! ([`Stability::Unknown`]); and an object of it is held by every other
//! consumer too, which may write into it, so it is held by code this
//! analysis does not see (`Members::unseen`).

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::domains::{
    AbstractDomain, StateValue,
    impls::{SetterVal, Stability},
    stores::{EnvVal, Heap, HeapValue},
};
use crate::ir::{ComponentId, ContextId, SourceRange, expr::Prim, types::HookLabel};

/// The closed contexts of the program (#28).
#[derive(Debug, Clone, Default)]
pub struct ProgramContexts {
    closed: HashMap<ContextId, ClosedContext>,
}

/// A closed context: where its provider elements are written, and what a
/// read returns with no provider above it.
#[derive(Debug, Clone)]
pub struct ClosedContext {
    /// The opening tag of every provider element of it the run's files
    /// write.
    pub providers: BTreeSet<SourceRange>,
    /// Its default value when it is a primitive literal; `None`: some other
    /// value, computed once when the module loads.
    pub default: Option<Prim>,
}

impl ClosedContext {
    /// What a read with no provider above it returns: one value for the
    /// module's lifetime, which no component's setter can be.
    fn default_value(&self) -> StateValue {
        match &self.default {
            Some(p) => crate::engine::fixpoint::prim_value(p),
            None => StateValue {
                reference: Stability::Stable,
                setter: SetterVal::Bottom,
                ..StateValue::top()
            },
        }
    }
}

impl ProgramContexts {
    pub fn new(closed: HashMap<ContextId, ClosedContext>) -> Self {
        ProgramContexts { closed }
    }

    pub fn get(&self, id: &ContextId) -> Option<&ClosedContext> {
        self.closed.get(id)
    }

    pub fn is_empty(&self) -> bool {
        self.closed.is_empty()
    }

    pub fn ids(&self) -> impl Iterator<Item = &ContextId> {
        self.closed.keys()
    }
}

/// What every read of a closed context returns.
#[derive(Debug, Clone)]
pub struct ContextCell {
    pub val: EnvVal<StateValue>,
    pub heap: Heap,
}

/// The components that build a context's provider elements, each with its
/// slots (#423).
pub type Movers = BTreeMap<ComponentId, Vec<HookLabel>>;

/// One evaluation of a provider element.
#[derive(Debug, Clone)]
struct Provided {
    context: ContextId,
    component: ComponentId,
    at: Option<SourceRange>,
    val: EnvVal<StateValue>,
    heap: Heap,
}

/// The cells of the closed contexts, filled once before the program's
/// analysis ([`ContextCells::fill`]).
#[derive(Debug, Default)]
pub struct ContextCells {
    cells: OnceCell<HashMap<ContextId, ContextCell>>,
    /// The provider elements the filling analyses evaluate.
    sink: RefCell<Option<Vec<Provided>>>,
    /// Per context, the components that build its provider elements, each
    /// with its slots, when every one of them renders only when a slot of
    /// its own or its props move (#423).
    movers: OnceCell<HashMap<ContextId, Movers>>,
    /// The components the program's analysis reaches top down: those whose
    /// props node the component tree places.
    placed: OnceCell<HashSet<ComponentId>>,
}

impl ContextCells {
    /// The cell every read of context `id` returns, once filled; `None` for
    /// a context read as before.
    pub fn cell(&self, id: &ContextId) -> Option<&ContextCell> {
        self.cells.get()?.get(id)
    }

    /// When a read of context `id` moves (#423): when a provider of it
    /// renders with another value, which happens only when a slot of the
    /// component that builds it moves, or its props do — each such
    /// component with its slots. `None` when some such component may render
    /// for another reason (a hook the analysis does not see into, a
    /// context it reads), or is rendered by code the analysis does not
    /// place.
    pub fn movers(&self, id: &ContextId) -> Option<&Movers> {
        let movers = self.movers.get()?.get(id)?;
        let placed = self.placed.get()?;
        movers.keys().all(|c| placed.contains(c)).then_some(movers)
    }

    /// The components the analysis reached top down.
    pub fn place(&self, reached: HashSet<ComponentId>) {
        let _ = self.placed.set(reached);
    }

    /// Is an element providing context `id` one only the program reads: a
    /// closed context, while the cells are filled, and one whose cell is
    /// complete afterwards.
    pub fn read_by_program(&self, contexts: &ProgramContexts, id: &ContextId) -> bool {
        match self.cells.get() {
            Some(cells) => cells.contains_key(id),
            None => contexts.get(id).is_some(),
        }
    }

    /// Start recording what the provider elements evaluated are given.
    pub fn start_filling(&self) {
        *self.sink.borrow_mut() = Some(Vec::new());
    }

    /// A provider element of `context`, at `at`, given `val`, whose sites
    /// `heap` holds: recorded while the cells are filled.
    pub fn provide(
        &self,
        context: &ContextId,
        component: ComponentId,
        at: Option<SourceRange>,
        val: &EnvVal<StateValue>,
        heap: Heap,
    ) {
        if let Some(sink) = self.sink.borrow_mut().as_mut() {
            sink.push(Provided {
                context: context.clone(),
                component,
                at,
                val: val.clone(),
                heap,
            });
        }
    }

    /// Fill the cells from what was recorded: one for each closed context
    /// every provider element of which was evaluated. `renders` says, of
    /// each component the filling analysed, its slots when it renders only
    /// when one of them or its props move.
    pub fn fill(
        &self,
        contexts: &ProgramContexts,
        renders: &HashMap<ComponentId, Option<Vec<HookLabel>>>,
    ) {
        let provided = self.sink.borrow_mut().take().unwrap_or_default();
        let mut seen: HashMap<&ContextId, BTreeSet<SourceRange>> = HashMap::new();
        for p in &provided {
            if let Some(at) = p.at {
                seen.entry(&p.context).or_default().insert(at);
            }
        }
        let mut cells = HashMap::new();
        let mut movers = HashMap::new();
        for (id, closed) in &contexts.closed {
            let complete = seen.get(id).map_or(closed.providers.is_empty(), |at| {
                closed.providers.is_subset(at)
            });
            if !complete {
                continue;
            }
            let mut val = EnvVal::Val(closed.default_value());
            let mut heap = Heap::new();
            let mut by: Option<Movers> = Some(BTreeMap::new());
            for p in provided.iter().filter(|p| p.context == *id) {
                val = val.join(&p.val);
                heap = heap.join(&p.heap);
                by = by.and_then(|mut by| {
                    let slots = renders.get(&p.component).cloned().flatten()?;
                    by.insert(p.component, slots);
                    Some(by)
                });
            }
            if let Some(by) = by {
                movers.insert(id.clone(), by);
            }
            cells.insert(id.clone(), read_elsewhere(val, heap));
        }
        let _ = self.cells.set(cells);
        let _ = self.movers.set(movers);
    }
}

/// `val`, whose objects `heap` holds, as a component other than the one
/// that computed it reads it.
fn read_elsewhere(val: EnvVal<StateValue>, heap: Heap) -> ContextCell {
    let mut read = Heap::new();
    for (id, cell) in heap.iter() {
        let cell = match cell {
            HeapValue::Obj(obj) => {
                let mut obj = obj.clone();
                for member in obj.named.values_mut() {
                    *member = reread(member);
                }
                for held in obj.others.iter_mut().chain(obj.class.as_deref_mut()) {
                    *held = reread(held);
                }
                obj.unseen = true;
                HeapValue::Obj(obj)
            }
            other => other.clone(),
        };
        read.insert(*id, cell);
    }
    ContextCell {
        val: reread(&val),
        heap: read,
    }
}

fn reread(ev: &EnvVal<StateValue>) -> EnvVal<StateValue> {
    let fresh_there = |v: &StateValue| {
        let mut v = v.clone();
        if matches!(v.reference, Stability::PerRender | Stability::MayBeFresh) {
            v.reference = Stability::Unknown;
        }
        v
    };
    match ev {
        EnvVal::Val(v) => EnvVal::Val(fresh_there(v)),
        EnvVal::Loc { sites, val } => EnvVal::Loc {
            sites: sites.clone(),
            val: fresh_there(val),
        },
    }
}
