//! The abstract heap: one cell per allocation site ([`Heap`]).
//!
//! The cells are a persistent map (ADR-045, amended for the heap): a clone
//! shares every cell, a write copies the one cell it changes, and
//! [`Heap::join`], [`Heap::widen`] and [`Heap::leq`] walk only the cells two
//! heaps do not share (`OrdMap::diff` skips shared subtrees and compares two
//! cells by allocation). Skipping a cell `c` both hold is exact by three
//! lattice laws: the cell join is idempotent (`c ⊔ c = c`), the cell
//! widening leaves an unchanged cell as it is (`c ∇ (c ⊔ c) = c`), and the
//! cell order is reflexive (`c ⊑ c`). They hold value by value: a
//! [`StateValue`]'s components join by hull, union or `||`, its interval
//! widens only a bound that grows and its other widenings are joins, and
//! `v ⊑ w` is `v ⊔ w == w`, reflexive since no interval bound is `NaN`
//! (#217); sites unite and object members merge from those. Equality is the
//! domain's, which every reader respects (an interval's `-0` bit is read
//! only where `0` is in its bounds). Tested here
//! (`a_cell_is_its_own_join_and_widening_and_below_itself`, and the joins of
//! heaps sharing a cell against the same joins visiting every cell) and per
//! value domain (`stability::join_idempotent_commutative`, `widen_equals_join`).

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::Arc,
};

use imbl::{OrdMap, ordmap::DiffItem};

use crate::{
    domains::{AbstractDomain, impls::StateValue},
    ir::{
        ComponentId,
        cfg::CFG,
        expr::{Accessor, Expr, accessor_of},
        free_vars::compute_free_vars,
        module::{AccessKey, AccessorNames, spells_number},
        types::{ExprId, HookLabel, Symbol, Var},
    },
};

use super::{AbstractEnv, EnvVal, Sites, map_get_or};

/// A closure [`Heap::reach_of`] reached: its site and its body.
pub type ReachedFn = (ExprId, Arc<CFG>);

/// The one member of a state slot's object ([`Heap::hold_in_slot`]), a key
/// no source spells.
const SLOT_KEY: &str = "[slot]";

/// The member every instance inherits that is its class.
pub const CONSTRUCTOR: &str = "constructor";

/// What a closure captures of its free names: their values, their sites and
/// their slot certificates ([`HeapValue::Fn`]).
struct Captures {
    values: HashMap<Symbol, StateValue>,
    locs: HashMap<Symbol, Sites>,
    slots: HashMap<Symbol, HookLabel>,
}

impl Captures {
    /// Each free name as `env` binds it where the closure is created, joined
    /// with what its cell holds ([`Heap::hold`]): every value a later
    /// statement may store in it. A name `env` does not bind yet is its cell
    /// alone; a name whose cell adds to it is no slot's read value.
    fn of<D: AbstractDomain>(
        free: &HashSet<Symbol>,
        env: &AbstractEnv<D>,
        held: &AbstractEnv<StateValue>,
    ) -> Self {
        let mut captures = Self {
            values: HashMap::new(),
            locs: HashMap::new(),
            slots: HashMap::new(),
        };
        for var in free {
            let now = env
                .contains(var)
                .then(|| env.lookup_env_val(var))
                .flatten()
                .and_then(|ev| Some((ev.as_val().as_state_value()?, ev.sites().cloned())));
            let later = held
                .lookup_env_val(var)
                .map(|ev| (ev.as_val(), ev.sites().cloned()));
            let (value, sites) = match (now, later) {
                (None, None) => continue,
                (Some((value, sites)), None) => {
                    if let Some(label) = env.slot_label(var) {
                        captures.slots.insert(var.clone(), label);
                    }
                    (value, sites)
                }
                (None, Some(later)) => later,
                (Some((value, sites)), Some((more, more_sites))) => {
                    let joined = value.join(&more);
                    if let Some(label) = env.slot_label(var).filter(|_| joined == value) {
                        captures.slots.insert(var.clone(), label);
                    }
                    (joined, Sites::join_opt(sites.as_ref(), more_sites.as_ref()))
                }
            };
            captures.values.insert(var.clone(), value);
            if let Some(sites) = sites {
                captures.locs.insert(var.clone(), sites);
            }
        }
        captures
    }
}

/// Value stored at a heap location (indexed by `ExprId` allocation site).
#[derive(Debug, Clone)]
pub enum HeapValue {
    /// A function literal: its params, body CFG, and the variables it captured.
    Fn {
        params: Vec<Var>,
        body_cfg: Arc<CFG>,
        /// Each free variable of the body: what it held at the creation, and
        /// may hold later ([`Heap::alloc_fn`]).
        captured: HashMap<Symbol, StateValue>,
        /// The allocation sites the captured names may point to: a closure
        /// the body calls through one runs wherever the closure is called,
        /// out of the body that created it too (#254).
        captured_locs: HashMap<Symbol, Sites>,
        /// The component whose scope the closure was created in. A call in
        /// that same component reads a captured variable as it is at the
        /// call too: JavaScript closures capture variables, not values, so an
        /// assignment after creation is visible (#215).
        owner: ComponentId,
        /// The captured names that were a state slot's read value at
        /// creation (`AbstractEnv::slot_label`): what the body's conditions
        /// on them change with (#197).
        captured_slots: HashMap<Symbol, HookLabel>,
        /// The function React's `useEffectEvent` hands back, which runs this
        /// body when called outside a render and throws when called during
        /// one ([`Heap::alloc_event`]).
        event: bool,
    },
    /// An abstract object: fields may be plain values or heap locations (for FnLit props).
    Obj(Members),
}

/// The members of an abstract object (#76).
///
/// `named` maps each member a constant names to what it may hold. `others` is
/// what a member no constant names was written with (`{ [k]: v }`), `None`
/// when nothing was. `open`: the object may also hold members nothing here
/// says, with any value — copied from a spread whose source the heap does not
/// place, or left out of a library object's contract. An object neither open
/// nor holding `others` has no own member beyond `named`, which is what lets
/// a later spread of it leave the members written before the spread in place.
///
/// `unseen`: code the analysis does not see holds this object (#258), so any
/// member may now hold anything. Unlike `open`, a fact about this object
/// only: the next object the site allocates is not yet held
/// ([`Heap::alloc_obj`]), and reads before its own escape see its members.
///
/// `persists`: the object outlives every render — `useRef`'s (#268). A
/// member keeps the sites written there and the setters (#351), an identity
/// React keeps across renders, and no other part of the value, which is
/// unknown: a literal stored there was fresh in the render that built it,
/// not in the one reading it. What is written there by the program is all it
/// holds until code the analysis does not see holds the object (#551).
///
/// An accessor (#321) is an entry under its [`accessor_key`]: the closure a
/// read (a getter) or a write (a setter) of the member it defines runs. A
/// read of that member is what the getter returned
/// ([`Heap::members`]), never the closure.
///
/// [`accessor_key`]: crate::ir::expr::accessor_key
#[derive(Debug, Clone, Default)]
pub struct Members {
    pub named: HashMap<Symbol, EnvVal<StateValue>>,
    pub others: Option<EnvVal<StateValue>>,
    pub open: bool,
    pub unseen: bool,
    pub persists: bool,
    /// An array: a literal's object, or the new one a builtin returns
    /// (#312), whose `length` is its own (#336) and whose methods are the
    /// language's. A property of the site, so a join keeps it from either
    /// side.
    pub array: bool,
    /// A plain object the library builds — React's props object, `useRef`'s
    /// — whose reads run no accessor but one a descriptor installed or a
    /// prototype the program set (#336,
    /// [`AccessorNames::may_run_off_plain`]). A property of the site, kept
    /// from either side as `array` is.
    pub plain: bool,
    /// An object literal of the program with no `__proto__` member: its
    /// prototype is `Object.prototype`, so a member it does not hold reads
    /// `undefined` unless that prototype may hold it (#340,
    /// [`AccessorNames::literal_may_inherit`]). A property of the site, kept
    /// from either side as `array` is.
    pub literal: bool,
    /// What a package's hook returns whose members its registry entry names
    /// (`useRouter()` of next, `useForm()` of react-hook-form, #298): a call
    /// of one of those members runs that package's documented member, never
    /// a DOM method. A property of the site, kept from either side as
    /// `array` is.
    pub registry: bool,
    /// A member may sit under a key no constant spells — a computed key, a
    /// write under an unknown key ([`Members::write_any`]) — so `others`
    /// may hold a member under any name, a symbol included. Without it an
    /// array's `others` are its entries at positions nothing fixes, which a
    /// name no number spells never selects (#530). Kept from either side as
    /// `array` is.
    pub keyed: bool,
    /// The class an instance was built by, which a read of `constructor`
    /// inherits (#538): whoever holds the instance reaches the class's
    /// static members. No own member, so a spread does not copy it.
    pub class: Option<Box<EnvVal<StateValue>>>,
}

impl Members {
    /// Exactly these members, and no other.
    pub fn exactly(named: HashMap<Symbol, EnvVal<StateValue>>) -> Self {
        Members {
            named,
            ..Members::default()
        }
    }

    /// These members, and others nothing here says.
    pub fn at_least(named: HashMap<Symbol, EnvVal<StateValue>>) -> Self {
        Members {
            named,
            open: true,
            ..Members::default()
        }
    }

    /// A weak write of `value` into `member`, or, `None`, under a key that
    /// may be any member: the values join and the sites unite, as two
    /// bindings of a name do at an env join. Of a value, an object that
    /// persists keeps the sites, the setters and that it is nullish.
    pub fn write(&mut self, member: Option<&Symbol>, value: &EnvVal<StateValue>) {
        let kept;
        let value = if self.persists {
            let held = value.as_val();
            let unknown = StateValue {
                setter: held.setter.clone(),
                ..StateValue::top()
            };
            let held = match held.is_nullish_only() {
                true => held,
                false => unknown,
            };
            kept = EnvVal::located(value.sites().cloned(), held);
            &kept
        } else {
            value
        };
        match member {
            Some(m) => {
                let joined = self
                    .named
                    .get(m)
                    .map_or_else(|| value.clone(), |old| old.join(value));
                self.named.insert(m.clone(), joined);
            }
            None => self.write_any(value),
        }
    }

    /// A write of `value` under a key that may be any member: it may land on
    /// every member, or add one.
    pub fn write_any(&mut self, value: &EnvVal<StateValue>) {
        for slot in self.named.values_mut() {
            *slot = slot.join(value);
        }
        self.hold_unplaced(value);
        self.keyed = true;
    }

    /// An entry at a position nothing fixes (an array element past a spread
    /// or an elision): a member no constant names may hold it, and no named
    /// member does, since each named one sits where its index says (#307).
    pub fn hold_unplaced(&mut self, value: &EnvVal<StateValue>) {
        self.others = Some(
            self.others
                .as_ref()
                .map_or_else(|| value.clone(), |o| o.join(value)),
        );
    }

    /// Writes of any value under keys nothing says: every member may now
    /// hold anything, and the object may hold members nothing says.
    pub fn write_unknown(&mut self) {
        let top = EnvVal::Val(StateValue::top());
        for slot in self.named.values_mut() {
            *slot = slot.join(&top);
        }
        self.open = true;
    }

    /// Every value an entry says a member may hold.
    pub fn values(&self) -> impl Iterator<Item = &EnvVal<StateValue>> {
        self.named
            .values()
            .chain(&self.others)
            .chain(self.class.as_deref())
    }

    /// The closures a read (`Get`) or a write (`Set`) of `member` runs: the
    /// accessors of that member, and of a computed name, which may be it.
    /// `None` is a key no constant names: every accessor of the half.
    pub fn accessors(&self, kind: Accessor, member: Option<&str>) -> BTreeSet<ExprId> {
        self.named
            .iter()
            .filter(|(k, _)| {
                accessor_of(k).is_some_and(|(half, m)| {
                    half == kind && (m.is_none() || member.is_none() || m == member)
                })
            })
            .filter_map(|(_, ev)| ev.locs())
            .flatten()
            .copied()
            .collect()
    }

    /// A member a literal writes as a value (`p: v`) or as an accessor
    /// replaces what it defined for that member before.
    pub fn define(&mut self, member: &str) {
        self.named.remove(member);
        self.named
            .retain(|k, _| accessor_of(k).is_none_or(|(_, m)| m != Some(member)));
    }

    /// Join into this object the writes `written` records: a member before
    /// its write holds what this object says, or what it lacks.
    pub fn overlay(&mut self, written: &Members) {
        for (m, ev) in &written.named {
            let joined = match self.named.get(m) {
                Some(before) => before.join(ev),
                None => self.lacking(m).join(ev),
            };
            self.named.insert(m.clone(), joined);
        }
        if let Some(others) = &written.others {
            self.write_any(others);
        }
        self.open |= written.open;
    }

    /// The object may hold a member, or a value, no entry says.
    pub fn is_open(&self) -> bool {
        self.open || self.unseen
    }

    /// A member `named` does not record is surely not this object's own: a
    /// literal no unseen code holds, which nothing wrote under a key no
    /// constant names, outliving no render.
    fn lacks_for_sure(&self) -> bool {
        self.literal && !self.is_open() && self.others.is_none() && !self.persists && !self.array
    }

    /// What `member`, which `named` lacks, may hold: `undefined` or what it
    /// inherits from the class, one of `others`, or anything when the object
    /// is open.
    fn lacking(&self, member: &str) -> EnvVal<StateValue> {
        let absent = EnvVal::Val(StateValue::undefined());
        let absent = match &self.class {
            Some(class) if member == CONSTRUCTOR => absent.join(class),
            _ => absent,
        };
        let known = self
            .others
            .as_ref()
            .map_or(absent.clone(), |o| o.join(&absent));
        match self.is_open() {
            true => known.join(&EnvVal::Val(StateValue::top())),
            false => known,
        }
    }

    /// Either object: a member one of them lacks holds there `undefined`, one
    /// of that object's `others`, or anything when that object is open.
    pub fn join(&self, other: &Self) -> Self {
        self.merge(other, EnvVal::join)
    }

    /// [`Members::join`] with the values widened, `self` the earlier one.
    pub fn widen(&self, other: &Self) -> Self {
        self.merge(other, EnvVal::widen)
    }

    fn merge(
        &self,
        other: &Self,
        merge: impl Fn(&EnvVal<StateValue>, &EnvVal<StateValue>) -> EnvVal<StateValue>,
    ) -> Self {
        let mut named = self.named.clone();
        for (m, ev) in &other.named {
            let merged = match self.named.get(m) {
                Some(mine) => merge(mine, ev),
                None => merge(&self.lacking(m), ev),
            };
            named.insert(m.clone(), merged);
        }
        for (m, ev) in named.iter_mut() {
            if !other.named.contains_key(m) {
                *ev = merge(ev, &other.lacking(m));
            }
        }
        let either = |a: Option<&EnvVal<StateValue>>, b: Option<&EnvVal<StateValue>>| match (a, b) {
            (Some(a), Some(b)) => Some(merge(a, b)),
            (a, b) => a.or(b).cloned(),
        };
        let others = either(self.others.as_ref(), other.others.as_ref());
        let class = either(self.class.as_deref(), other.class.as_deref()).map(Box::new);
        Members {
            named,
            others,
            open: self.open || other.open,
            unseen: self.unseen || other.unseen,
            persists: self.persists || other.persists,
            array: self.array || other.array,
            plain: self.plain || other.plain,
            literal: self.literal || other.literal,
            registry: self.registry || other.registry,
            keyed: self.keyed || other.keyed,
            class,
        }
    }

    /// `self ⊑ other`, member by member.
    pub fn leq(&self, other: &Self) -> bool {
        self.named
            .iter()
            .all(|(m, ev)| other.named.get(m).is_some_and(|o| ev.leq(o)))
            && [
                (self.others.as_ref(), other.others.as_ref()),
                (self.class.as_deref(), other.class.as_deref()),
            ]
            .into_iter()
            .all(|(a, b)| match (a, b) {
                (None, _) => true,
                (Some(a), Some(b)) => a.leq(b),
                (Some(_), None) => false,
            })
            && (!self.open || other.open)
            && (!self.unseen || other.unseen)
            && (!self.persists || other.persists)
            && (!self.array || other.array)
            && (!self.plain || other.plain)
            && (!self.literal || other.literal)
            && (!self.keyed || other.keyed)
    }
}

/// One heap cell, shared between the heaps cloned from one another until one
/// of them writes it (ADR-045, amended for the heap). Two cells are equal when
/// they are the same allocation: what lets a join or an order test skip what
/// two heaps share (see the module doc).
#[derive(Debug, Clone)]
struct Cell {
    value: Arc<HeapValue>,
    by: Path,
}

impl PartialEq for Cell {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.value, &other.value) && self.by == other.by
    }
}

/// Where a call runs a body: the call's id and the position of what it runs
/// (an argument's, or [`CALLEE`]).
///
/// [`CALLEE`]: crate::engine::calls::CALLEE
pub type CallAt = (ExprId, usize);

/// The calls one run of a body is nested in, outermost first: which run of
/// the body a literal in it is evaluated by. Empty for a body nothing of the
/// program calls (a render, an effect, a handler); `None` for several runs
/// nothing tells apart.
#[derive(Debug, Clone, PartialEq)]
pub struct Path(Option<Arc<[CallAt]>>);

impl Default for Path {
    fn default() -> Self {
        Path(Some(Arc::new([])))
    }
}

impl Path {
    pub const SEVERAL: Path = Path(None);

    /// The run `at` makes from a body this path runs; `None` when the caller
    /// cannot tell the run from its others.
    pub fn through(&self, at: Option<CallAt>) -> Path {
        Path(match (&self.0, at) {
            (Some(calls), Some(at)) => Some(calls.iter().copied().chain([at]).collect()),
            _ => None,
        })
    }

    fn join(&self, other: &Path) -> Path {
        match self == other {
            true => self.clone(),
            false => Path::SEVERAL,
        }
    }

    fn leq(&self, other: &Path) -> bool {
        other.0.is_none() || self == other
    }
}

/// Abstract heap: maps allocation-site `ExprId`s to `HeapValue`s.
/// Populated by `eval_expr` for `FnLit`/`ObjectLit`/`ArrayLit` nodes.
///
/// The cells are a persistent map (an [`OrdMap`] of shared cells): a clone
/// is O(1) and shares every cell until one side writes it.
///
/// A cell stands for every object its site allocates. A literal evaluated
/// again by the same run of its body ([`Path`]) replaces the cell: that run's
/// next pass, or a loop's next turn, whose env covers the earlier ones. One
/// evaluated by another run (`const a = on(f), b = on(g)`) joins it, since
/// the objects of both runs are alive.
///
/// `escaped` are the sites code the analysis does not see holds a reference
/// to (#254): an argument of a callee it does not run, a hook's argument, a
/// member written into an object it does not place, what such a closure
/// returns. That code may call every closure they reach, at any time —
/// [`Heap::escaped_fns`].
///
/// `assigned` is every value a body stored in a name it does not declare —
/// a closure's assignment to a variable of the scope it was created in, an
/// effect's to one of the render (#258). Such a name is one variable every
/// body that binds it shares, and any of those bodies may run between two
/// of another's statements, so each statement starts from the join
/// ([`Heap::share_assigned`]). Kept across passes, like the cells.
///
/// `held` is, per name, every value a statement stored in it that a closure
/// created earlier may read: each reassignment, by whatever body, and each
/// declaration a closure created before it may see ([`Heap::hold`]). A
/// closure holds its variables, not their values: it captures each free
/// name's binding at its creation joined with the name's cell, and a body
/// resuming after an `await` or a `yield` reads its free names' cells again
/// ([`Heap::resume`]). Kept across passes, so a write the order of a pass
/// puts after a closure's run is read by the next pass (#531).
///
/// `written` is, per object site, every write made into one of its objects
/// after the literal built it ([`Heap::write_after`]): a closure that ran
/// after the read, a later effect. The next object the site allocates
/// starts from it as well ([`Heap::alloc_obj`]), so a write the order of a
/// pass put after the read is seen by the read of the next pass (#258).
///
/// `returned` is, per getter (#321), the join of what every run of it at a
/// read returned, kept across passes: what a read of its member is. A getter
/// no run of which is recorded may return anything, a new object included.
///
/// `defined` is what the heap knows of the objects it does not place (#334):
/// the member names some accessor of the program defines, the same in every
/// heap of one program ([`Heap::with_defined`]). A read or a write of such a
/// name on an object no site places, or of a member a placed object does not
/// hold (its prototype's), may run one ([`Heap::unseen_accessor`]).
#[derive(Debug, Default)]
pub struct Heap {
    cells: OrdMap<ExprId, Cell>,
    escaped: BTreeSet<ExprId>,
    assigned: AbstractEnv<StateValue>,
    held: AbstractEnv<StateValue>,
    written: HashMap<ExprId, Members>,
    returned: HashMap<ExprId, EnvVal<StateValue>>,
    /// Some object of the heap may hold an accessor: when not, no read or
    /// write runs one, which [`Heap::has_accessors`] lets a caller skip.
    accessors: bool,
    defined: std::sync::Arc<AccessorNames>,
    /// The last [`Heap::hand_over`], kept with the cells it left. A cache,
    /// not a fact of the heap: never cloned, joined or compared.
    hand_memo: Option<Box<HandMemo>>,
}

/// What [`Heap::reach_of`] finds: the setters and the closures reached.
type Reach = (Vec<(ComponentId, HookLabel)>, Vec<ReachedFn>);

/// Setters and closure sites a value reaches one way
/// ([`Heap::reach_members`], [`crate::engine::CallRelation::record_reached`]).
pub type Reached = (Vec<(ComponentId, HookLabel)>, Vec<ExprId>);

/// One [`Heap::hand_over`] and the cells after it.
#[derive(Debug)]
struct HandMemo {
    sites: Sites,
    cells: OrdMap<ExprId, Cell>,
    reach: Option<Reach>,
    held: Vec<(ComponentId, HookLabel)>,
}

impl Clone for Heap {
    fn clone(&self) -> Self {
        let _profile = crate::profile::phase("heap:clone");
        crate::profile::count("heap:clone cells", self.cells.len() as u64);
        Heap {
            cells: self.cells.clone(),
            escaped: self.escaped.clone(),
            assigned: self.assigned.clone(),
            held: self.held.clone(),
            written: self.written.clone(),
            returned: self.returned.clone(),
            accessors: self.accessors,
            defined: self.defined.clone(),
            hand_memo: None,
        }
    }
}

/// What an implicit call of members of objects consults
/// ([`Heap::holders`]).
#[derive(Debug, Default)]
pub struct Holders {
    /// The objects whose own members it may read and call — each object,
    /// and each prototype a `__proto__` member places — the object `this`
    /// in every call.
    pub holders: BTreeSet<ExprId>,
    /// What an array's entries may be: `Array.prototype.toString` joins
    /// them, converting each.
    pub entries: Option<EnvVal<StateValue>>,
    /// Some object may inherit a member from a prototype the heap does not
    /// place: code the analysis does not see, called with that object as
    /// `this`.
    pub handed: bool,
}

/// What a member read finds where nothing holds it.
static UNDEFINED: std::sync::LazyLock<EnvVal<StateValue>> =
    std::sync::LazyLock::new(|| EnvVal::Val(StateValue::undefined()));

/// What a getter no recorded run bounds returns: anything, a new object
/// included, and never a must-fresh one.
static UNRUN: std::sync::LazyLock<EnvVal<StateValue>> = std::sync::LazyLock::new(|| {
    EnvVal::Val(
        StateValue::top().join(&StateValue::reference(crate::domains::Stability::PerRender)),
    )
});

impl Heap {
    pub fn new() -> Self {
        Self::default()
    }

    /// Some object may hold an accessor (#321), or the program defines one
    /// an object the heap does not place may hold (#334).
    pub fn has_accessors(&self) -> bool {
        self.accessors || !self.defined.is_empty()
    }

    /// This heap, for a program whose accessors define `defined` (#334).
    pub fn with_defined(mut self, defined: std::sync::Arc<AccessorNames>) -> Self {
        self.defined = defined;
        self
    }

    /// An empty heap of the same program: what it knows of the objects it
    /// does not place, and nothing else.
    pub fn blank(&self) -> Heap {
        Heap::new().with_defined(self.defined.clone())
    }

    /// The member names some accessor of the program defines (#334).
    pub fn defined(&self) -> &AccessorNames {
        &self.defined
    }

    /// May a read or a write of `key` off what `sites` place (`None`:
    /// nothing) run an accessor where the heap places nothing: on an object
    /// no site places, or past the members a placed one holds (#334)? A call
    /// the analysis cannot see, then. Off plain objects the library built
    /// only, only an accessor such an object's chain may hold (#336); off
    /// arrays only, likewise, as no literal of the program defines an
    /// accessor on an array (#530).
    pub fn unseen_accessor(&self, sites: Option<&Sites>, key: AccessKey<'_>) -> bool {
        match sites {
            Some(s) if self.plain(s) => self.defined.may_run_off_plain(key),
            Some(s) if self.arrays(s) => self.defined.may_run_off_array(key),
            _ => self.defined.may_run(key),
        }
    }

    /// Is every object `sites` may name a plain object the library built,
    /// and nothing else (#336)?
    pub fn plain(&self, sites: &Sites) -> bool {
        !sites.open
            && !sites.ids.is_empty()
            && sites
                .ids
                .iter()
                .all(|id| matches!(self.get(*id), Some(HeapValue::Obj(m)) if m.plain))
    }

    /// Does the heap hold the members of everything `sites` may name: closed
    /// sites, each an object? It records no member of a function, so a write
    /// there lands nowhere it reads (#330).
    pub fn objects(&self, sites: &Sites) -> bool {
        !sites.open
            && sites
                .ids
                .iter()
                .all(|id| matches!(self.get(*id), Some(HeapValue::Obj(_))))
    }

    /// May `value`, placed at `sites`, be a function the analysis knows of
    /// (#455): a setter it names, or a site that is a closure or a class's
    /// value? The reference kind covers objects and functions alike, so a
    /// reference no site places is not read as one, nor is ⊤: what they are
    /// lies beyond the heap (#458).
    pub fn may_be_function(&self, value: &StateValue, sites: Option<&Sites>) -> bool {
        !value.setters().is_empty()
            || sites.is_some_and(|s| {
                s.ids.iter().any(|id| match self.get(*id) {
                    Some(HeapValue::Obj(o)) => o.named.contains_key(crate::ir::expr::CONSTRUCT_KEY),
                    Some(HeapValue::Fn { .. }) => true,
                    None => false,
                })
            })
    }

    /// What `typeof` returns for every object `sites` may name, when it is
    /// one answer (#544): `"function"` for a closure or a class value,
    /// `"object"` for a literal, an array, or an object React builds.
    /// Anything else the heap holds may be either.
    pub fn typeof_name(&self, sites: &Sites) -> Option<&'static str> {
        let name = |id: &ExprId| match self.get(*id)? {
            HeapValue::Fn { .. } => Some("function"),
            HeapValue::Obj(o) if o.named.contains_key(crate::ir::expr::CONSTRUCT_KEY) => {
                Some("function")
            }
            HeapValue::Obj(o) => (o.literal || o.array || o.plain).then_some("object"),
        };
        let mut ids = sites.ids.iter();
        let first = name(ids.next()?)?;
        (!sites.open && ids.all(|id| name(id) == Some(first))).then_some(first)
    }

    /// Is every object `sites` may name an array, and nothing else (#336,
    /// #312)?
    pub fn arrays(&self, sites: &Sites) -> bool {
        !sites.open
            && !sites.ids.is_empty()
            && sites
                .ids
                .iter()
                .all(|id| matches!(self.get(*id), Some(HeapValue::Obj(m)) if m.array))
    }

    /// What an implicit call of `members` of the objects at `sites` consults
    /// (#360, #530): the members each holds, or inherits from a prototype
    /// its `__proto__` places ([`Holders::holders`]); an array's,
    /// `Array.prototype`'s, which convert its entries
    /// ([`TO_PRIMITIVE`]) or iterate them, and call nothing of the program; a
    /// plain object's or a literal's, `Object.prototype`'s, which call
    /// nothing of the program either; what a package's hook returns
    /// ([`Members::registry`]), its package's, which holds it already. Any
    /// other prototype — of an object a
    /// spread of something unplaced or unseen code filled, of a class
    /// instance, a class, a library's object — is one the heap does not
    /// place ([`Holders::handed`]). A function's members are
    /// `Function.prototype`'s: the heap holds none of its own (#330).
    ///
    /// [`TO_PRIMITIVE`]: crate::ir::expr::TO_PRIMITIVE
    pub fn holders(&self, sites: &Sites, members: &[&str]) -> Holders {
        let mut out = Holders::default();
        let mut stack: Vec<ExprId> = sites.ids.iter().copied().collect();
        let mut seen = BTreeSet::new();
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            let Some(HeapValue::Obj(obj)) = self.get(id) else {
                continue;
            };
            out.holders.insert(id);
            if obj.array {
                for entry in obj.values() {
                    out.entries = Some(match out.entries.take() {
                        Some(e) => e.join(entry),
                        None => entry.clone(),
                    });
                }
            }
            let own = members.iter().all(|m| obj.named.contains_key(*m));
            if own || obj.array || obj.plain || obj.registry {
                continue;
            }
            match obj.named.get("__proto__") {
                Some(proto) => match proto.sites() {
                    Some(s) => {
                        stack.extend(s.ids.iter().copied());
                        out.handed |= s.open;
                    }
                    None => out.handed |= !proto.as_val().is_nullish_only(),
                },
                None => out.handed |= !obj.literal || obj.is_open() || obj.persists,
            }
        }
        out
    }

    /// One run of the getter at `site` returned `value` (`None`: it ran no
    /// body, so it may return anything).
    pub fn record_getter(&mut self, site: ExprId, value: Option<&EnvVal<StateValue>>) {
        let value = value.unwrap_or(&UNRUN);
        let joined = match self.returned.get(&site) {
            Some(old) => old.join(value),
            None => value.clone(),
        };
        self.returned.insert(site, joined);
    }

    /// What a read through the getter at `site` is, and whether a recorded
    /// run bounds it.
    fn getter_returned(&self, site: ExprId) -> (&EnvVal<StateValue>, bool) {
        match self.returned.get(&site) {
            Some(v) => (v, true),
            None => (&UNRUN, false),
        }
    }

    /// The closures a read (`Get`) or write (`Set`) of `member` of a value
    /// pointing to `sites` runs ([`Members::accessors`]).
    pub fn accessors(&self, sites: &Sites, kind: Accessor, member: Option<&str>) -> Sites {
        let ids = sites
            .ids
            .iter()
            .filter_map(|id| match self.get(*id) {
                Some(HeapValue::Obj(obj)) => Some(obj.accessors(kind, member)),
                _ => None,
            })
            .flatten();
        Sites::closed(ids)
    }

    /// A body that does not declare `var` assigned it what `env` binds it
    /// to (#258).
    pub fn record_assign<D: AbstractDomain>(&mut self, var: &str, env: &AbstractEnv<D>) {
        self.assigned.join_binding_from(var, env);
    }

    /// Join into every name `env` binds what the bodies that assign it
    /// without declaring it stored there (#258).
    pub fn share_assigned<D: AbstractDomain>(&self, env: &mut AbstractEnv<D>) {
        for var in self.assigned.names() {
            if env.contains(var) {
                env.join_binding_from(var, &self.assigned);
            }
        }
    }

    /// A statement stored in `var` what `env` binds it to, which a closure
    /// created earlier may read (#531).
    pub fn hold<D: AbstractDomain>(&mut self, var: &str, env: &AbstractEnv<D>) {
        self.held.join_binding_from(var, env);
    }

    /// A body resumes after an `await` or a `yield`: any statement may have
    /// run in between, so each name it binds and does not declare is also
    /// what its cell holds (#531).
    pub fn resume<D: AbstractDomain>(&self, env: &mut AbstractEnv<D>, declared: &HashSet<Symbol>) {
        for var in self.held.names() {
            if env.contains(var) && !declared.contains(var) {
                env.join_binding_from(var, &self.held);
            }
        }
    }

    /// Some object `sites` may denote is a ref ([`Members::persists`]) code
    /// the analysis does not see holds: it may read `current` at any time.
    pub fn unseen_ref(&self, sites: &Sites) -> bool {
        sites
            .ids
            .iter()
            .any(|id| matches!(self.get(*id), Some(HeapValue::Obj(o)) if o.persists && o.unseen))
    }

    pub fn insert(&mut self, id: ExprId, val: HeapValue) {
        self.insert_by(id, val, &Path::default());
    }

    /// The run `by` allocates `val` at site `id`: the cell's new value when
    /// that run alone allocated there, joined with the cell otherwise.
    fn insert_by(&mut self, id: ExprId, val: HeapValue, by: &Path) {
        let cell = match self.cells.get(&id) {
            Some(old) if *by == Path::SEVERAL || old.by != *by => Cell {
                value: Arc::new(merge_cell(&old.value, &val, false).unwrap_or(val)),
                by: Path::SEVERAL,
            },
            _ => Cell {
                value: Arc::new(val),
                by: by.clone(),
            },
        };
        self.cells.insert(id, cell);
    }

    /// An object literal evaluated at site `id`: what the literal puts
    /// there, and every write made into an object of the site after its
    /// literal (#258). Neither the values the literal held in an earlier
    /// pass nor what unseen code may have done to an earlier object is
    /// kept: the new object is not held by it yet.
    pub fn alloc_obj(&mut self, id: ExprId, mut members: Members, by: &Path) {
        if let Some(written) = self.written.get(&id) {
            members.overlay(written);
        }
        self.accessors |= members.named.keys().any(|k| accessor_of(k).is_some());
        self.insert_by(id, HeapValue::Obj(members), by);
    }

    /// Apply `write` to the object at site `id`, and keep it for the
    /// objects the site allocates next.
    /// A write may define an accessor: a class's, on its instance (#335).
    pub fn write_after(&mut self, id: ExprId, write: impl Fn(&mut Members)) {
        if let Some(HeapValue::Obj(obj)) = self.get_mut(id) {
            write(obj);
            self.accessors |= obj.named.keys().any(|k| accessor_of(k).is_some());
            write(self.written.entry(id).or_default());
        }
    }

    /// Code the analysis does not see now holds `sites`. It may write any
    /// member of every object it reaches through members, from here on
    /// (#258): each is marked `unseen`. A closure it reaches runs with the
    /// handlers ([`Heap::escaped_fns`]), its own writes landing where they
    /// do. Returns the setters those objects hold: that code may call them
    /// (#291).
    pub fn escape(&mut self, sites: &Sites) -> Vec<(ComponentId, HookLabel)> {
        self.escaped.extend(sites.ids.iter().copied());
        let mut stack: Vec<ExprId> = sites.ids.iter().copied().collect();
        let mut seen = BTreeSet::new();
        let mut held = Vec::new();
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            if let Some(HeapValue::Obj(obj)) = self.get(id) {
                stack.extend(obj.values().filter_map(EnvVal::locs).flatten().copied());
                held.extend(obj.values().flat_map(|ev| ev.as_val().setters()));
                // A cell another heap shares is copied only to change it.
                if !obj.unseen
                    && let Some(HeapValue::Obj(obj)) = self.get_mut(id)
                {
                    obj.unseen = true;
                }
            }
        }
        held
    }

    /// A value at `sites` handed to code the analysis does not see:
    /// [`Heap::reach_of`] when `reach` (what the call relation records),
    /// then [`Heap::escape`], whose setters come second.
    ///
    /// When the last hand-over was of the same sites and the cells are the
    /// ones it left (pointer for pointer: no cell changed since), both
    /// answers are that hand-over's and the escape is already done. Exact
    /// because an escape changes only the `unseen` marks and the escaped
    /// set: the walks of both read neither, so they find on these cells
    /// what they found before the marks; every object the escape reaches is
    /// marked already and the sites are escaped already, so a second escape
    /// would change nothing.
    pub fn hand_over(
        &mut self,
        sites: &Sites,
        reach: bool,
    ) -> (Option<Reach>, Vec<(ComponentId, HookLabel)>) {
        if let Some(memo) = self.hand_memo_for(sites, reach) {
            return (memo.reach.clone().filter(|_| reach), memo.held.clone());
        }
        let reached = reach.then(|| self.reach_of(sites));
        let held = self.escape(sites);
        self.hand_memo = Some(Box::new(HandMemo {
            sites: sites.clone(),
            cells: self.cells.clone(),
            reach: reached.clone(),
            held: held.clone(),
        }));
        (reached, held)
    }

    /// The last hand-over, when [`Heap::hand_over`] of `sites` may answer
    /// with it.
    fn hand_memo_for(&self, sites: &Sites, reach: bool) -> Option<&HandMemo> {
        self.hand_memo.as_deref().filter(|memo| {
            memo.sites == *sites
                && memo.cells.ptr_eq(&self.cells)
                && (memo.reach.is_some() || !reach)
                && sites.ids.iter().all(|id| self.escaped.contains(id))
        })
    }

    /// What a value at `sites` reaches, without escaping anything: the
    /// setters the objects on the way hold, and the closures (by site, with
    /// their bodies) it is or holds through members. What the call relation
    /// records of a value handed to a callee (ADR-047): the code given it may
    /// call those closures. A closure's captures are not followed (#453):
    /// a call runs its body, and what that body calls, hands on and returns
    /// is recorded where it does so ([`crate::engine::calls::RETURNED`]).
    ///
    /// It reads neither the `unseen` marks nor the escaped set, which is
    /// what lets [`Heap::hand_over`] reuse an answer across an escape: a
    /// change that makes it read either must invalidate that memo.
    pub fn reach_of(&self, sites: &Sites) -> Reach {
        let mut stack: Vec<ExprId> = sites.ids.iter().copied().collect();
        let mut seen = BTreeSet::new();
        let (mut setters, mut fns) = (Vec::new(), Vec::new());
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            match self.get(id) {
                Some(HeapValue::Obj(obj)) => {
                    stack.extend(obj.values().filter_map(EnvVal::locs).flatten().copied());
                    setters.extend(obj.values().flat_map(|ev| ev.as_val().setters()));
                }
                Some(HeapValue::Fn { body_cfg, .. }) => {
                    fns.push((id, Arc::clone(body_cfg)));
                }
                None => {}
            }
        }
        (setters, fns)
    }

    /// What a value at `sites` holds through the members of the objects it
    /// is (an array's entries included), and of the objects those hold, at
    /// any depth: the setters stored there and the closures found there.
    /// Code given the value reaches these without calling it; a closure's
    /// captures are not followed, since only a call of the closure reads
    /// them.
    pub fn reach_members(&self, sites: &Sites) -> Reached {
        let mut stack: Vec<ExprId> = sites
            .ids
            .iter()
            .filter(|id| matches!(self.get(**id), Some(HeapValue::Obj(_))))
            .copied()
            .collect();
        let mut seen = BTreeSet::new();
        let (mut setters, mut fns) = (Vec::new(), Vec::new());
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            match self.get(id) {
                Some(HeapValue::Obj(obj)) => {
                    stack.extend(obj.values().filter_map(EnvVal::locs).flatten().copied());
                    setters.extend(obj.values().flat_map(|ev| ev.as_val().setters()));
                }
                // Reached from an object: held through a member, even if
                // the value may also be this closure itself.
                Some(HeapValue::Fn { .. }) => fns.push(id),
                None => {}
            }
        }
        (setters, fns)
    }

    /// The closures an escaped site reaches, through the members of the
    /// objects on the way and the captures of the closures, in site order.
    /// Read when they are run, not when they escape: a member written after
    /// the object escaped is reachable too. A function of the program a
    /// closure captures ([`ComponentId::MODULE_FUNCTIONS`]) is not: the
    /// closure can only call it, which its own run does, or hand it on,
    /// return it or store it, which escapes it there (#485).
    pub fn escaped_fns(&self) -> Vec<ExprId> {
        // [`Heap::reachable`]'s walk, keeping the closures' sites only.
        let mut seen = std::collections::HashSet::new();
        let mut fns: Vec<ExprId> = Vec::new();
        let mut stack: Vec<ExprId> = self.escaped.iter().copied().collect();
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            match self.get(id) {
                Some(HeapValue::Obj(obj)) => {
                    stack.extend(obj.values().filter_map(EnvVal::locs).flatten().copied());
                }
                Some(HeapValue::Fn { captured_locs, .. }) => {
                    fns.push(id);
                    stack.extend(
                        captured_locs
                            .values()
                            .flat_map(|s| s.ids.iter().copied())
                            .filter(|c| !self.is_module_function(*c)),
                    );
                }
                None => {}
            }
        }
        fns.sort();
        fns
    }

    /// The closure at `id` is a function of the program a component names
    /// ([`ComponentId::MODULE_FUNCTIONS`]).
    pub fn is_module_function(&self, id: ExprId) -> bool {
        matches!(self.get(id), Some(HeapValue::Fn { owner, .. }) if *owner == ComponentId::MODULE_FUNCTIONS)
    }

    /// Allocate a `HeapValue::Fn` at site `id`, capturing the body's free
    /// vars: what `env` binds each to, joined with the name's cell
    /// ([`Heap::hold`]); a name `env` does not bind yet is its cell alone. A
    /// free name neither binds (a global, `Object`, `window`) is no capture:
    /// the body reads it free, as the code around the closure does (#428).
    ///
    /// The single place a FnLit becomes a heap closure — shared by every
    /// statement arm (`Let`/`Assign`/`MemberWrite`) and by prop evaluation.
    pub fn alloc_fn<D: AbstractDomain>(
        &mut self,
        id: ExprId,
        params: &[Var],
        body_cfg: &Arc<CFG>,
        env: &AbstractEnv<D>,
        owner: ComponentId,
        by: &Path,
    ) {
        let Captures {
            values,
            locs,
            slots,
        } = Captures::of(&compute_free_vars(body_cfg), env, &self.held);
        self.insert_by(
            id,
            HeapValue::Fn {
                params: params.to_vec(),
                body_cfg: Arc::clone(body_cfg),
                captured: values,
                captured_locs: locs,
                owner,
                captured_slots: slots,
                event: false,
            },
            by,
        );
    }

    /// At `id`, the function React's `useEffectEvent` hands back for the
    /// closure at `of`, when `of` is one: a function of its own — a new one
    /// at every render — whose call runs the latest committed argument, with
    /// the call's arguments, outside a render, and throws during one
    /// (react-dom 19.3.1 `cjs/react-dom-client.development.js:9060-9082`,
    /// `ref.impl` set at commit, :15817). Its body and captures are the
    /// closure's. `false` when `of` is no closure.
    pub fn alloc_event(&mut self, id: ExprId, of: ExprId) -> bool {
        let Some(HeapValue::Fn {
            params,
            body_cfg,
            captured,
            captured_locs,
            owner,
            captured_slots,
            ..
        }) = self.get(of)
        else {
            return false;
        };
        let event = HeapValue::Fn {
            params: params.clone(),
            body_cfg: Arc::clone(body_cfg),
            captured: captured.clone(),
            captured_locs: captured_locs.clone(),
            owner: *owner,
            captured_slots: captured_slots.clone(),
            event: true,
        };
        self.insert(id, event);
        true
    }

    /// The function at `id` is one `useEffectEvent` hands back
    /// ([`Heap::alloc_event`]).
    pub fn is_event(&self, id: ExprId) -> bool {
        matches!(self.get(id), Some(HeapValue::Fn { event: true, .. }))
    }

    pub fn get(&self, id: ExprId) -> Option<&HeapValue> {
        self.cells.get(&id).map(|c| &*c.value)
    }

    /// Is `member` of every object `sites` may be a member a package's
    /// registry entry names ([`Members::registry`])?
    pub fn registry_member(&self, sites: &Sites, member: &str) -> bool {
        !sites.open
            && !sites.ids.is_empty()
            && sites.ids.iter().all(|id| {
                matches!(self.get(*id), Some(HeapValue::Obj(obj))
                    if obj.registry && obj.named.contains_key(member))
            })
    }

    /// What `member` of a value pointing to `sites` may be: the entry of each
    /// site that records it, in site order, and whether it may also be what
    /// no entry says — the sites are open, or one of them is not an object
    /// recording the member (#240). An object that does not name the member
    /// may still hold it among its `others` (#76); a literal that surely
    /// does not hold it reads `undefined` there, unless its prototype may
    /// hold it (#340).
    ///
    /// `None` is a key no constant names (`xs[i]`, `o[c ? "a" : "b"]`): it
    /// may select any member, so the read is every entry of every object, and
    /// open, since it may also select a member no entry says (#307).
    ///
    /// A props object's spread key (`<C {...rest} />`) is no member: it
    /// stands for the members of what it spreads, read in turn, where a
    /// source that lacks the member leaves it to the others (#371, #470).
    pub fn members(&self, sites: &Sites, member: Option<&str>) -> (Vec<&EnvVal<StateValue>>, bool) {
        let mut ids: Vec<_> = sites.ids.iter().copied().collect();
        ids.sort();
        let given = ids.len();
        let mut seen: BTreeSet<ExprId> = ids.iter().copied().collect();
        // A read through a getter is what its runs returned (#321).
        let mut open = sites.open;
        let mut entries = Vec::new();
        let mut at = 0;
        while let Some(&id) = ids.get(at) {
            let spread_source = at >= given;
            at += 1;
            let Some(HeapValue::Obj(obj)) = self.get(id) else {
                open = true;
                continue;
            };
            for (_, source) in obj.named.iter().filter(|(k, _)| is_spread_key(k)) {
                match source.sites() {
                    Some(s) => {
                        open |= s.open;
                        ids.extend(s.ids.iter().copied().filter(|i| seen.insert(*i)));
                    }
                    None => open = true,
                }
            }
            let Some(member) = member else {
                entries.extend(
                    obj.named
                        .iter()
                        .filter(|(k, _)| !is_spread_key(k))
                        .map(|(_, v)| v)
                        .chain(&obj.others)
                        .chain(obj.class.as_deref()),
                );
                self.through(obj.accessors(Accessor::Get, None), &mut entries);
                open = true;
                continue;
            };
            let getters = obj.accessors(Accessor::Get, Some(member));
            if member == CONSTRUCTOR && !spread_source && !obj.named.contains_key(member) {
                entries.extend(obj.class.as_deref());
            }
            match obj {
                obj if obj.named.contains_key(member) => {
                    entries.push(&obj.named[member]);
                    open |= obj.unseen;
                }
                // Entries at positions nothing fixes sit at indexes: a name
                // no number spells reads one only off an object that may
                // hold a member under a key no constant spells (#530).
                Members {
                    others: Some(others),
                    keyed,
                    ..
                } if *keyed || spells_number(member) => {
                    entries.push(others);
                    open = true;
                }
                obj if !getters.is_empty() => {
                    open |= obj.is_open();
                }
                // A spread copies own members only.
                obj if spread_source && obj.lacks_for_sure() => {}
                // A literal that does not hold the member reads its
                // prototype's, `Object.prototype`'s: `undefined` unless that
                // one may hold it (#340).
                obj if obj.lacks_for_sure()
                    && !self.defined.literal_may_inherit(AccessKey::Named(member)) =>
                {
                    entries.push(&UNDEFINED);
                }
                _ => open = true,
            }
            open |= self.through(getters, &mut entries);
        }
        (entries, open)
    }

    /// Push what a read through each of `getters` is; `true` when a getter
    /// no recorded run bounds is among them.
    fn through<'h>(
        &'h self,
        getters: BTreeSet<ExprId>,
        entries: &mut Vec<&'h EnvVal<StateValue>>,
    ) -> bool {
        let mut unbounded = false;
        for g in getters {
            let (returned, bounded) = self.getter_returned(g);
            entries.push(returned);
            unbounded |= !bounded;
        }
        unbounded
    }

    /// The allocation sites `member` of a value pointing to `sites` may be
    /// ([`Heap::members`]), open when it may also be something no site
    /// places; `None` when no entry places any.
    pub fn member_sites(&self, sites: &Sites, member: Option<&str>) -> Option<Sites> {
        let (entries, open) = self.members(sites, member);
        let sites = entries.into_iter().fold(
            Sites {
                open,
                ..Sites::default()
            },
            |acc, ev| match ev.sites() {
                Some(s) => acc.join(s),
                None => acc.opened(),
            },
        );
        (!sites.ids.is_empty()).then_some(sites)
    }

    /// The part of the heap reachable from `roots`: every location a member
    /// of a reachable object or a capture of a reachable closure points to,
    /// transitively. What a child receives with its props — a closure inside
    /// an object prop (`api={{ tick: cb }}`) is as callable as one passed
    /// directly (#216), and so is one a closure prop calls (#254).
    pub fn reachable(&self, roots: impl IntoIterator<Item = ExprId>) -> Heap {
        let _profile = crate::profile::phase("heap:reachable");
        let mut out = Heap::new();
        let mut stack: Vec<ExprId> = roots.into_iter().collect();
        while let Some(id) = stack.pop() {
            if out.cells.contains_key(&id) {
                continue;
            }
            let Some(cell) = self.cells.get(&id) else {
                continue;
            };
            match &*cell.value {
                HeapValue::Obj(obj) => {
                    stack.extend(obj.values().filter_map(EnvVal::locs).flatten().copied());
                }
                HeapValue::Fn { captured_locs, .. } => {
                    stack.extend(captured_locs.values().flat_map(|s| s.ids.iter().copied()));
                }
            }
            // The part shares its cells with the whole.
            out.cells.insert(id, cell.clone());
        }
        out.accessors = self.accessors;
        out.defined = self.defined.clone();
        out
    }

    /// Whether a run of the closure at `closure` may read or write something
    /// of `component`, through what it captured and the members of the
    /// objects on the way ([`Heap::reachable`]'s walk): a site `site_owner`
    /// gives to `component` (one of its range, or its own props object), a
    /// closure it owns, one of its setters, or a site `site_owner` gives to
    /// no one, which counts. Another component's site, its props object
    /// among them, is not `component`'s: the walk goes on through its members
    /// (ADR-049). A name the closure did not capture is not its own, so the
    /// caller's scope is not among what it reaches.
    pub fn may_touch(
        &self,
        closure: ExprId,
        component: ComponentId,
        site_owner: impl Fn(ExprId) -> Option<ComponentId>,
    ) -> bool {
        let own = |v: &StateValue| v.setters().iter().any(|(o, _)| *o == component);
        let mut stack = vec![closure];
        let mut seen = BTreeSet::new();
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            match site_owner(id) {
                Some(owner) if owner != component => {}
                _ => return true,
            }
            match self.get(id) {
                Some(HeapValue::Fn {
                    owner,
                    captured,
                    captured_locs,
                    ..
                }) => {
                    if *owner == component || captured.values().any(own) {
                        return true;
                    }
                    stack.extend(captured_locs.values().flat_map(|s| s.ids.iter().copied()));
                }
                Some(HeapValue::Obj(obj)) => {
                    if obj.values().any(|ev| own(&ev.as_val())) {
                        return true;
                    }
                    stack.extend(obj.values().filter_map(EnvVal::locs).flatten().copied());
                }
                None => {}
            }
        }
        false
    }

    /// The cell at `id`, to change it: copied first when another heap
    /// shares it.
    pub fn get_mut(&mut self, id: ExprId) -> Option<&mut HeapValue> {
        self.cells.get_mut(&id).map(|c| Arc::make_mut(&mut c.value))
    }

    /// Store `value` into the state slot whose hook's site is `site` (#471):
    /// React hands the slot's value back at every read, so the slot points
    /// where every value stored into it does — its initial value and each
    /// write, joined as two bindings of a name are, a value no site places
    /// opening it. The slot is an object of its own at that site, where no
    /// literal allocates; only where it points is kept, its value is the
    /// state store's.
    pub fn hold_in_slot(&mut self, site: ExprId, value: &EnvVal<StateValue>) {
        let val = value.as_val();
        if val.is_bottom() && value.sites().is_none() {
            return;
        }
        let kind = match val.is_nullish_only() {
            true => StateValue::undefined(),
            false => StateValue::top(),
        };
        let kept = EnvVal::located(value.sites().cloned(), kind);
        if self.get(site).is_none() {
            self.insert(site, HeapValue::Obj(Members::default()));
        }
        if let Some(HeapValue::Obj(slot)) = self.get_mut(site) {
            slot.write(Some(&SLOT_KEY.to_string()), &kept);
        }
    }

    /// Where the state slot whose hook's site is `site` points
    /// ([`Heap::hold_in_slot`]): `None` before anything is stored into it,
    /// or when nothing stored into it is placed.
    pub fn slot_sites(&self, site: ExprId) -> Option<Sites> {
        match self.get(site) {
            Some(HeapValue::Obj(slot)) => slot.named.get(SLOT_KEY)?.sites().cloned(),
            _ => None,
        }
    }

    /// The cells, in site order.
    pub fn iter(&self) -> impl Iterator<Item = (&ExprId, &HeapValue)> {
        self.cells.iter().map(|(id, c)| (id, &*c.value))
    }

    /// Pointwise join: union of keys, join values at shared keys.
    /// `Fn` entries join their captured env (body CFG is structural: same site → same body);
    /// `Obj` entries join member by member — one literal evaluated in two
    /// envs (two call sites of a child, #175) is either object. A site that
    /// escaped in either heap has escaped.
    pub fn join(&self, other: &Self) -> Self {
        self.merge(other, false)
    }

    /// [`Heap::join`] with every value widened, `self` the earlier heap: the
    /// members of an object, a closure's captures and the shared names grow
    /// to a bound the fixpoint reaches (#258).
    pub fn widen(&self, other: &Self) -> Self {
        self.merge(other, true)
    }

    fn merge(&self, other: &Self, widen: bool) -> Self {
        let _profile = crate::profile::phase("heap:join");
        crate::profile::count(
            "heap:join cells",
            (self.cells.len() + other.cells.len()) as u64,
        );
        // Only the cells the two heaps do not share: a cell both hold is its
        // own join and its own widening (see the module doc).
        let mut result = self.cells.clone();
        for item in self.cells.diff(&other.cells) {
            match item {
                DiffItem::Add(id, theirs) => {
                    result.insert(*id, theirs.clone());
                }
                DiffItem::Update {
                    old: (_, mine),
                    new: (id, theirs),
                } => {
                    if let Some(merged) = merge_cell(&mine.value, &theirs.value, widen) {
                        let cell = Cell {
                            value: Arc::new(merged),
                            by: mine.by.join(&theirs.by),
                        };
                        result.insert(*id, cell);
                    }
                }
                DiffItem::Remove(..) => {}
            }
        }
        let mut written = self.written.clone();
        for (id, theirs) in &other.written {
            let merged = match (written.get(id), widen) {
                (None, _) => theirs.clone(),
                (Some(mine), true) => mine.widen(&mine.join(theirs)),
                (Some(mine), false) => mine.join(theirs),
            };
            written.insert(*id, merged);
        }
        let mut returned = self.returned.clone();
        for (id, theirs) in &other.returned {
            let merged = match (returned.get(id), widen) {
                (None, _) => theirs.clone(),
                (Some(mine), true) => mine.widen(&mine.join(theirs)),
                (Some(mine), false) => mine.join(theirs),
            };
            returned.insert(*id, merged);
        }
        Heap {
            cells: result,
            escaped: self.escaped.union(&other.escaped).copied().collect(),
            assigned: merge_names(&self.assigned, &other.assigned, widen),
            held: merge_names(&self.held, &other.held, widen),
            written,
            returned,
            accessors: self.accessors || other.accessors,
            defined: match Arc::ptr_eq(&self.defined, &other.defined) {
                true => self.defined.clone(),
                false => {
                    let mut both = (*self.defined).clone();
                    both.extend(&other.defined);
                    Arc::new(both)
                }
            },
            hand_memo: None,
        }
    }

    /// `self ⊑ other`: every entry of `self` is in `other`, a closure's
    /// captures and an object's members each below the other's, and every
    /// escaped site of `self` escaped in `other`.
    pub fn leq(&self, other: &Self) -> bool {
        let _profile = crate::profile::phase("heap:leq");
        crate::profile::count("heap:leq cells", self.cells.len() as u64);
        // A cell both heaps share is below itself (the order is reflexive);
        // a cell only `self` holds is below nothing.
        self.escaped.is_subset(&other.escaped)
            && self.cells.diff(&other.cells).all(|item| match item {
                DiffItem::Add(..) => true,
                DiffItem::Remove(..) => false,
                DiffItem::Update {
                    old: (_, a),
                    new: (_, b),
                } => a.by.leq(&b.by) && cell_leq(&a.value, &b.value),
            })
            && self
                .written
                .iter()
                .all(|(id, w)| other.written.get(id).is_some_and(|o| w.leq(o)))
            && self
                .returned
                .iter()
                .all(|(id, r)| other.returned.get(id).is_some_and(|o| r.leq(o)))
            && names_leq(&self.assigned, &other.assigned)
            && names_leq(&self.held, &other.held)
    }
}

/// Per name, `mine` merged with `theirs` ([`Heap::merge`]).
fn merge_names(
    mine: &AbstractEnv<StateValue>,
    theirs: &AbstractEnv<StateValue>,
    widen: bool,
) -> AbstractEnv<StateValue> {
    let mut merged = mine.clone();
    for var in theirs.names() {
        match widen {
            true => merged.widen_binding_from(var, theirs),
            false => merged.join_binding_from(var, theirs),
        };
    }
    merged
}

/// Every binding of `a` below `b`'s.
fn names_leq(a: &AbstractEnv<StateValue>, b: &AbstractEnv<StateValue>) -> bool {
    let mut theirs = b.clone();
    a.names().all(|var| !theirs.join_binding_from(var, a))
}

fn is_spread_key(key: &str) -> bool {
    key.starts_with(crate::ir::expr::SPREAD_KEY_PREFIX)
}

/// One cell of `self` below the cell of `other` at the same site
/// ([`Heap::leq`]).
fn cell_leq(hv: &HeapValue, other: &HeapValue) -> bool {
    match (hv, other) {
        (
            HeapValue::Fn {
                captured: a,
                captured_locs: la,
                ..
            },
            HeapValue::Fn {
                captured: b,
                captured_locs: lb,
                ..
            },
        ) => {
            a.iter().all(|(k, v)| {
                let w = map_get_or(b, k, StateValue::bottom);
                v.join(&w) == w
            }) && la.iter().all(|(k, s)| {
                lb.get(k)
                    .is_some_and(|t| s.ids.is_subset(&t.ids) && (!s.open || t.open))
            })
        }
        (HeapValue::Obj(a), HeapValue::Obj(b)) => a.leq(b),
        _ => false,
    }
}

/// The join (`widen`: the widening) of two cells at one site
/// ([`Heap::join`]); `None` keeps `mine`, a cell of another kind than
/// `theirs`.
fn merge_cell(mine: &HeapValue, theirs: &HeapValue, widen: bool) -> Option<HeapValue> {
    match mine {
        HeapValue::Fn {
            params,
            body_cfg,
            captured: cap_self,
            captured_locs: locs_self,
            owner,
            captured_slots: slots_self,
            event,
        } => {
            let HeapValue::Fn {
                captured: cap_other,
                captured_locs: locs_other,
                captured_slots: slots_other,
                ..
            } = theirs
            else {
                return None;
            };
            let mut joined_cap = cap_self.clone();
            for (k, v) in cap_other {
                let cur = map_get_or(&joined_cap, k, StateValue::bottom);
                let next = match widen {
                    true => cur.widen(&cur.join(v)),
                    false => cur.join(v),
                };
                joined_cap.insert(k.clone(), next);
            }
            let joined_locs = locs_self
                .keys()
                .chain(locs_other.keys())
                .filter_map(|k| {
                    let s = Sites::join_opt(locs_self.get(k), locs_other.get(k))?;
                    Some((k.clone(), s))
                })
                .collect();
            // A certificate survives only where both agree.
            let joined_slots = slots_self
                .iter()
                .filter(|(k, l)| slots_other.get(*k) == Some(*l))
                .map(|(k, l)| (k.clone(), *l))
                .collect();
            Some(HeapValue::Fn {
                params: params.clone(),
                body_cfg: Arc::clone(body_cfg),
                captured: joined_cap,
                captured_locs: joined_locs,
                owner: *owner,
                captured_slots: joined_slots,
                event: *event,
            })
        }
        HeapValue::Obj(mine) => {
            let HeapValue::Obj(theirs) = theirs else {
                return None;
            };
            let merged = match widen {
                true => mine.widen(&mine.join(theirs)),
                false => mine.join(theirs),
            };
            Some(HeapValue::Obj(merged))
        }
    }
}

/// The allocation sites `expr` may denote, chasing member chains through the
/// heap: `o.a.f` resolves as far as the objects on the way record their
/// members. `None` for anything the heap cannot place (a call, a primitive, an
/// unbound variable) — the caller then falls back to the expression's value.
/// Open when the chain may also denote something no site places (#240).
///
/// One walker so every consumer — the field evaluator, the `let` binder, the
/// object-literal member map — agrees on what a chain points to; the old
/// `Expr::Var` special cases each stopped at the first segment.
pub fn resolve_locs<D: AbstractDomain>(
    expr: &Expr,
    env: &AbstractEnv<D>,
    heap: &Heap,
) -> Option<Sites> {
    resolve_locs_with(expr, env, heap, &|_| None)
}

/// [`resolve_locs`], a call placed where `returned` says its value points
/// (#333): what a pass recorded its bodies returning.
pub fn resolve_locs_with<D: AbstractDomain>(
    expr: &Expr,
    env: &AbstractEnv<D>,
    heap: &Heap,
    returned: &dyn Fn(ExprId) -> Option<Sites>,
) -> Option<Sites> {
    let (obj, member) = match expr {
        Expr::Var(v) => return env.lookup_env_val(v).and_then(|ev| ev.sites().cloned()),
        Expr::TSAnnotated(inner) => return resolve_locs_with(inner, env, heap, returned),
        Expr::Call { id, .. } | Expr::New { id, .. } => return returned(*id),
        Expr::FieldAccess { obj, field } => (obj, Some(field.clone())),
        // A constant index is a member read (`t[1]`, `o["k"]`, `o[k]` with
        // `k` one string); any other index may be any member (#307), as
        // `eval_index_access` reads it.
        Expr::IndexAccess { arr, idx } => (arr, member_key(idx, env)),
        _ => return None,
    };
    heap.member_sites(
        &resolve_locs_with(obj, env, heap, returned)?,
        member.as_deref(),
    )
}

/// The one member a key expression names, when it names one: a literal
/// string or non-negative integer, or a value that is one of them
/// ([`StateValue::as_member_key`]). The single reading of a computed key —
/// an index read, an index write, a computed member of a literal (#76).
pub fn member_key<D: AbstractDomain>(key: &Expr, env: &AbstractEnv<D>) -> Option<Symbol> {
    use crate::ir::expr::Prim;
    match key.peel_ts() {
        Expr::Lit(Prim::Int(i)) if *i >= 0 => Some(i.to_string()),
        Expr::Lit(Prim::String(s)) => Some(s.clone()),
        Expr::Var(v) => env.lookup(v).as_state_value()?.as_member_key(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domains::impls::Interval;

    fn obj(step: f64) -> Heap {
        let mut h = Heap::new();
        let members = HashMap::from([(
            "step".to_string(),
            EnvVal::Val(StateValue::number(Interval::point(step))),
        )]);
        h.insert(ExprId(7), HeapValue::Obj(Members::exactly(members)));
        h
    }

    #[test]
    fn a_member_one_object_lacks_may_be_undefined_or_one_of_its_others() {
        // #76: `{ a: 1 }` joined with `{ [k]: 2 }` — `a` may be 1, or 2 under
        // `k`, or absent.
        let one = |v: f64| EnvVal::Val(StateValue::number(Interval::point(v)));
        let a = Members::exactly(HashMap::from([("a".to_string(), one(1.0))]));
        let mut b = Members::default();
        b.write_any(&one(2.0));
        let j = a.join(&b);
        let got = &j.named["a"];
        assert!(one(1.0).leq(got) && one(2.0).leq(got));
        assert!(got.as_val().undef, "absent from the other object: {got:?}");
        assert!(a.leq(&j) && b.leq(&j));
        assert!(!j.leq(&a), "the join holds others `a` does not");
    }

    /// #340: a member a literal does not hold reads `undefined`, closed,
    /// unless its prototype may hold it or the heap knows nothing of the
    /// program; an object that is no literal (a class's instance) stays open.
    #[test]
    fn a_member_a_literal_lacks_reads_undefined_unless_its_prototype_may_hold_it() {
        let sites = Sites::closed([ExprId(7)]);
        let lit = |literal: bool| {
            let mut members = Members::exactly(HashMap::new());
            members.literal = literal;
            HeapValue::Obj(members)
        };
        let mut program = AccessorNames::scanned();
        program.supply(Some("g"));
        let mut h = Heap::new().with_defined(Arc::new(program));
        h.insert(ExprId(7), lit(true));
        let (entries, open) = h.members(&sites, Some("f"));
        assert!(!open);
        assert!(entries.len() == 1 && entries[0].as_val().is_nullish_only());
        assert!(h.member_sites(&sites, Some("f")).is_none());
        for name in ["g", "toString"] {
            assert!(h.members(&sites, Some(name)).1, "{name}");
        }
        assert!(h.members(&sites, None).1, "a key no constant names");
        h.insert(ExprId(7), lit(false));
        assert!(h.members(&sites, Some("f")).1, "no literal");
        let mut unknown = Heap::new();
        unknown.insert(ExprId(7), lit(true));
        assert!(unknown.members(&sites, Some("f")).1, "no scan");
    }

    #[test]
    fn a_read_of_a_member_no_constant_names_is_one_of_the_others() {
        let mut h = obj(0.0);
        let sites = Sites::closed([ExprId(7)]);
        assert!(h.members(&sites, Some("other")).0.is_empty());
        if let Some(HeapValue::Obj(o)) = h.get_mut(ExprId(7)) {
            o.write_any(&EnvVal::Val(StateValue::number(Interval::point(1.0))));
        }
        let (entries, open) = h.members(&sites, Some("other"));
        assert_eq!(entries.len(), 1);
        assert!(open, "the member may also be absent");
        // Written under a key that may be `step` as well.
        let step = &h.members(&sites, Some("step")).0[0].as_val();
        assert_eq!(step.num, Interval::point(0.0).hull(&Interval::point(1.0)));
    }

    #[test]
    fn a_read_under_a_key_no_constant_names_is_every_entry_and_open() {
        // #307: `o[k]` may select `step`, a member under `others`, or a
        // member no entry says.
        let mut h = obj(0.0);
        if let Some(HeapValue::Obj(o)) = h.get_mut(ExprId(7)) {
            o.others = Some(EnvVal::Val(StateValue::reference(
                crate::domains::impls::Stability::PerRender,
            )));
        }
        let (entries, open) = h.members(&Sites::closed([ExprId(7)]), None);
        assert_eq!(entries.len(), 2, "`step` and the others: {entries:?}");
        assert!(open, "the key may name a member no entry says");
    }

    /// What a closure of `parent` reaches, as `may_touch` walks it: an object
    /// of `parent` holding `member` under `m`, captured as `o`.
    fn parent_closure(parent: ComponentId, member: EnvVal<StateValue>) -> (Heap, ExprId) {
        let base = parent.site_base();
        let (f, o) = (ExprId(base + 1), ExprId(base + 2));
        let mut h = Heap::new();
        h.insert(
            o,
            HeapValue::Obj(Members::exactly(HashMap::from([("m".to_string(), member)]))),
        );
        h.insert(
            f,
            HeapValue::Fn {
                params: vec![],
                body_cfg: Arc::new(crate::test_support::single_block_cfg(vec![])),
                captured: HashMap::new(),
                captured_locs: HashMap::from([("o".to_string(), Sites::closed([o]))]),
                owner: parent,
                captured_slots: HashMap::new(),
                event: false,
            },
        );
        (h, f)
    }

    /// `typeof` of placed objects (#544): one answer only when every site
    /// gives it and no unplaced object may be among them. An object the
    /// heap holds without saying what built it may be a function.
    #[test]
    fn typeof_of_placed_objects_is_their_one_kind() {
        use crate::test_support::cid;
        let (mut h, f) = parent_closure(cid(0), EnvVal::Val(StateValue::top()));
        let (literal, array, plain, class, bare) = (
            ExprId::fresh(),
            ExprId::fresh(),
            ExprId::fresh(),
            ExprId::fresh(),
            ExprId::fresh(),
        );
        h.insert(
            literal,
            HeapValue::Obj(Members {
                literal: true,
                ..Members::default()
            }),
        );
        h.insert(
            array,
            HeapValue::Obj(Members {
                array: true,
                ..Members::default()
            }),
        );
        h.insert(
            plain,
            HeapValue::Obj(Members {
                plain: true,
                ..Members::default()
            }),
        );
        let construct = (
            crate::ir::expr::CONSTRUCT_KEY.to_string(),
            EnvVal::Val(StateValue::top()),
        );
        h.insert(
            class,
            HeapValue::Obj(Members::exactly(HashMap::from([construct]))),
        );
        h.insert(bare, HeapValue::Obj(Members::default()));
        let of = |ids: &[ExprId]| h.typeof_name(&Sites::closed(ids.iter().copied()));
        assert_eq!(of(&[f]), Some("function"));
        assert_eq!(of(&[class, f]), Some("function"));
        assert_eq!(of(&[literal, array, plain]), Some("object"));
        assert_eq!(of(&[literal, f]), None);
        assert_eq!(of(&[bare]), None);
        assert_eq!(of(&[ExprId::fresh()]), None);
        assert_eq!(of(&[]), None);
        let open = Sites {
            ids: [literal].into_iter().collect(),
            open: true,
        };
        assert_eq!(h.typeof_name(&open), None);
    }

    #[test]
    fn a_closure_touches_a_component_through_its_sites_setters_and_props_object() {
        use crate::test_support::cid;
        let (parent, child) = (cid(0), cid(1));
        let located =
            |id: u64| EnvVal::located(Some(Sites::closed([ExprId(id)])), StateValue::top());
        let (parent_props, child_props, unowned) =
            (ExprId::fresh(), ExprId::fresh(), ExprId::fresh());
        let site_owner = |id: ExprId| {
            ComponentId::site_owner(id)
                .or((id == parent_props).then_some(parent))
                .or((id == child_props).then_some(child))
        };
        // Only the parent's own: nothing of the child.
        let (h, f) = parent_closure(parent, EnvVal::Val(StateValue::top()));
        assert!(!h.may_touch(f, child, site_owner));
        // A site of the child's range.
        let (h, f) = parent_closure(parent, located(child.site_base() + 3));
        assert!(h.may_touch(f, child, site_owner));
        // A setter of the child.
        let (h, f) = parent_closure(parent, EnvVal::Val(StateValue::component_setter(child, 0)));
        assert!(h.may_touch(f, child, site_owner));
        // The child's props object.
        let (h, f) = parent_closure(parent, located(child_props.0));
        assert!(h.may_touch(f, child, site_owner));
        // The parent's props object: the parent's, and nothing of the child
        // through its members.
        let (mut h, f) = parent_closure(parent, located(parent_props.0));
        h.insert(
            parent_props,
            HeapValue::Obj(Members::exactly(HashMap::new())),
        );
        assert!(!h.may_touch(f, child, site_owner));
        // … unless a member holds something of the child.
        h.insert(
            parent_props,
            HeapValue::Obj(Members::exactly(HashMap::from([(
                "on".to_string(),
                EnvVal::Val(StateValue::component_setter(child, 0)),
            )]))),
        );
        assert!(h.may_touch(f, child, site_owner));
        // A site no one owns: counted.
        let (h, f) = parent_closure(parent, located(unowned.0));
        assert!(h.may_touch(f, child, site_owner));
    }

    #[test]
    fn a_run_replaces_what_it_allocated_and_joins_what_another_did() {
        let site = ExprId(7);
        let holding = |v: f64| {
            let value = EnvVal::Val(StateValue::number(Interval::point(v)));
            Members::exactly(HashMap::from([("m".to_string(), value)]))
        };
        let range = |lo, hi| {
            let number = |v| StateValue::number(Interval::point(v));
            number(lo).join(&number(hi))
        };
        let read = |heap: &Heap| heap.members(&Sites::closed([site]), Some("m")).0[0].as_val();
        let first = Path::default().through(Some((ExprId(1), 0)));
        let second = Path::default().through(Some((ExprId(2), 0)));

        let mut heap = Heap::new();
        heap.alloc_obj(site, holding(1.0), &first);
        heap.alloc_obj(site, holding(2.0), &first);
        assert_eq!(read(&heap), range(2.0, 2.0));

        let alone = heap.clone();
        heap.alloc_obj(site, holding(5.0), &second);
        assert_eq!(read(&heap), range(2.0, 5.0));
        heap.alloc_obj(site, holding(3.0), &first);
        assert_eq!(read(&heap), range(2.0, 5.0));
        assert!(alone.leq(&heap) && !heap.leq(&alone));

        let mut unknown = alone;
        unknown.alloc_obj(site, holding(5.0), &Path::SEVERAL);
        assert_eq!(read(&unknown), range(2.0, 5.0));
    }

    #[test]
    fn one_object_from_two_envs_joins_member_by_member() {
        let (a, b) = (obj(0.0), obj(1.0));
        let j = a.join(&b);
        assert!(a.leq(&j) && b.leq(&j));
        assert!(!b.leq(&a), "a member moved: the heap is not below");
    }

    #[test]
    fn a_ref_member_keeps_the_sites_and_the_setters_written_there() {
        // #351: a setter keeps its identity across renders, a value does not.
        let unknown = |setter| StateValue {
            setter,
            ..StateValue::top()
        };
        let set = crate::test_support::cid(0);
        let mut r = Members {
            persists: true,
            ..Members::default()
        };
        let written =
            StateValue::component_setter(set, 0).join(&StateValue::number(Interval::point(1.0)));
        let at = Sites::closed([ExprId(3)]);
        r.write(
            Some(&"current".to_string()),
            &EnvVal::located(Some(at.clone()), written),
        );
        let held = &r.named["current"];
        assert_eq!(held.sites(), Some(&at));
        let setter = StateValue::component_setter(set, 0).setter;
        assert_eq!(held.as_val(), unknown(setter));
    }

    #[test]
    fn a_conversion_consults_the_prototypes_the_heap_places_and_hands_the_others() {
        // #360: what `${o}` reads the conversion members of.
        let to = |ids: &[u64]| {
            EnvVal::located(
                Some(Sites::closed(ids.iter().map(|i| ExprId(*i)))),
                StateValue::top(),
            )
        };
        let literal = |named: Vec<(&str, EnvVal<StateValue>)>| {
            HeapValue::Obj(Members {
                literal: true,
                ..Members::exactly(named.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
            })
        };
        let mut h = Heap::new();
        // 1: a literal with `toString`; 2: one whose `__proto__` is 1;
        // 3: an array holding 1; 4: a class instance; 5: a literal a spread
        // of something unplaced filled; 6: a plain literal.
        h.insert(ExprId(1), literal(vec![("toString", to(&[9]))]));
        h.insert(
            ExprId(2),
            HeapValue::Obj(Members::exactly(HashMap::from([(
                "__proto__".to_string(),
                to(&[1]),
            )]))),
        );
        let mut array = Members::exactly(HashMap::from([("0".to_string(), to(&[1]))]));
        array.array = true;
        h.insert(ExprId(3), HeapValue::Obj(array));
        h.insert(ExprId(4), HeapValue::Obj(Members::default()));
        h.insert(
            ExprId(5),
            HeapValue::Obj(Members {
                literal: true,
                ..Members::at_least(HashMap::new())
            }),
        );
        h.insert(ExprId(6), literal(vec![("a", to(&[9]))]));
        let at = |id: u64| h.holders(&Sites::closed([ExprId(id)]), &crate::ir::expr::TO_PRIMITIVE);

        let own = at(1);
        assert_eq!(own.holders, BTreeSet::from([ExprId(1)]));
        assert!(!own.handed && own.entries.is_none());
        let inherited = at(2);
        assert_eq!(inherited.holders, BTreeSet::from([ExprId(1), ExprId(2)]));
        assert!(!inherited.handed);
        let array = at(3);
        assert_eq!(
            array.entries.as_ref().and_then(EnvVal::sites),
            Some(&Sites::closed([ExprId(1)]))
        );
        assert!(!array.handed);
        assert!(at(4).handed, "a class instance's prototype is not placed");
        assert!(at(5).handed, "a spread of something unplaced may bring one");
        let plain = at(6);
        assert!(!plain.handed, "Object.prototype's");
        assert!(plain.entries.is_none());
    }

    #[test]
    fn a_spread_hands_over_the_members_of_its_source_not_the_source() {
        // #371: a props object holds a spread's source under its key.
        let to = |id: u64| EnvVal::located(Some(Sites::closed([ExprId(id)])), StateValue::top());
        let mut h = Heap::new();
        h.insert(
            ExprId(1),
            HeapValue::Obj(Members::exactly(HashMap::from([(
                "onClick".to_string(),
                to(8),
            )]))),
        );
        h.insert(
            ExprId(2),
            HeapValue::Obj(Members::at_least(HashMap::from([
                ("title".to_string(), to(9)),
                ("...5".to_string(), to(1)),
            ]))),
        );
        let sites = |vs: Vec<&EnvVal<StateValue>>| -> BTreeSet<ExprId> {
            vs.into_iter()
                .flat_map(|v| v.sites().into_iter().flat_map(|s| s.ids.iter().copied()))
                .collect()
        };
        let all = h.members(&Sites::closed([ExprId(2)]), None).0;
        assert_eq!(sites(all), BTreeSet::from([ExprId(8), ExprId(9)]));
        let click = h.members(&Sites::closed([ExprId(2)]), Some("onClick")).0;
        assert_eq!(sites(click), BTreeSet::from([ExprId(8)]));
    }

    #[test]
    fn a_member_read_of_a_props_object_reads_its_spread_sources() {
        // #470: `<D {...api} title={t} />`, `D` reading `props.onClick`.
        let to = |id: u64| EnvVal::located(Some(Sites::closed([ExprId(id)])), StateValue::top());
        let mut h = Heap::new();
        let mut source = Members::exactly(HashMap::from([("onClick".to_string(), to(8))]));
        source.literal = true;
        h.insert(ExprId(1), HeapValue::Obj(source));
        h.insert(
            ExprId(2),
            HeapValue::Obj(Members::at_least(HashMap::from([
                ("title".to_string(), to(9)),
                ("...5".to_string(), to(1)),
            ]))),
        );
        let props = Sites::closed([ExprId(2)]);
        let (click, open) = h.members(&props, Some("onClick"));
        assert_eq!(click.len(), 1);
        assert_eq!(click[0].sites(), Some(&Sites::closed([ExprId(8)])));
        assert!(open, "the props object may hold what no entry says");
        // A source that surely lacks the member leaves the props object's own.
        let (title, open) = h.members(&props, Some("title"));
        assert_eq!(title.len(), 1);
        assert_eq!(title[0].sites(), Some(&Sites::closed([ExprId(9)])));
        assert!(!open);
    }

    /// Cells of every shape the join and the order read: a closure with
    /// captures of each kind of value, sites open and closed, a slot
    /// certificate; objects with sites, `others` and every flag; an interval
    /// whose `-0` bit is set off `0` (a join rewrites it, equal still).
    fn cells() -> Vec<HeapValue> {
        let set = crate::test_support::cid(0);
        let num = |lo: f64, hi: f64, may_neg_zero: bool| {
            StateValue::number(Interval {
                lo,
                hi,
                is_int: true,
                may_neg_zero,
            })
        };
        let captured = HashMap::from([
            ("n".to_string(), num(1.0, 2.0, true)),
            ("s".to_string(), StateValue::str_singleton("a".to_string())),
            ("set".to_string(), StateValue::component_setter(set, 0)),
            (
                "u".to_string(),
                StateValue::undefined().join(&StateValue::null()),
            ),
            ("t".to_string(), StateValue::top()),
        ]);
        let closure = HeapValue::Fn {
            params: vec!["e".to_string()],
            body_cfg: Arc::new(crate::test_support::single_block_cfg(vec![])),
            captured,
            captured_locs: HashMap::from([
                ("o".to_string(), Sites::closed([ExprId(1), ExprId(2)])),
                ("p".to_string(), Sites::closed([ExprId(3)]).opened()),
            ]),
            owner: set,
            captured_slots: HashMap::from([("n".to_string(), 0)]),
            event: false,
        };
        let located = |ids: &[u64], v: StateValue| {
            EnvVal::located(Some(Sites::closed(ids.iter().map(|i| ExprId(*i)))), v)
        };
        let mut object = Members::exactly(HashMap::from([
            ("f".to_string(), located(&[4], StateValue::top())),
            ("x".to_string(), EnvVal::Val(num(-1.0, 0.0, true))),
        ]));
        object.others = Some(located(&[5], StateValue::str_singleton("b".to_string())));
        let flagged = Members {
            open: true,
            unseen: true,
            persists: true,
            array: true,
            plain: true,
            literal: true,
            ..object.clone()
        };
        vec![closure, HeapValue::Obj(object), HeapValue::Obj(flagged)]
    }

    /// Two cells that are each below the other, and the same certificates.
    fn same_cell(a: &HeapValue, b: &HeapValue) -> bool {
        let slots = |hv: &HeapValue| match hv {
            HeapValue::Fn { captured_slots, .. } => Some(captured_slots.clone()),
            HeapValue::Obj(_) => None,
        };
        cell_leq(a, b) && cell_leq(b, a) && slots(a) == slots(b)
    }

    #[test]
    fn a_cell_is_its_own_join_and_widening_and_below_itself() {
        // What lets `Heap::join`, `Heap::widen` and `Heap::leq` skip a cell
        // two heaps share: the cell join is idempotent, the widening leaves
        // an unchanged cell as it is, and the cell order is reflexive.
        for cell in cells() {
            assert!(cell_leq(&cell, &cell.clone()), "{cell:?}");
            for widen in [false, true] {
                let merged = merge_cell(&cell, &cell.clone(), widen).expect("same kind");
                assert!(same_cell(&merged, &cell), "widen={widen}: {merged:?}");
            }
        }
    }

    /// `heap` with every cell a copy of its own: nothing shared with
    /// `heap`, so a join or an order test with it visits every cell.
    fn unshared(heap: &Heap) -> Heap {
        let mut copy = heap.clone();
        for (id, hv) in heap.iter() {
            copy.insert(*id, hv.clone());
        }
        copy
    }

    /// Each cell of `a` the same as `b`'s, and the same sites.
    fn same_heap(a: &Heap, b: &Heap) -> bool {
        a.cells.keys().eq(b.cells.keys())
            && a.iter().all(|(id, hv)| same_cell(hv, b.get(*id).unwrap()))
    }

    /// `a` and `b` hold one allocation at `id`.
    fn shares(a: &Heap, b: &Heap, id: u64) -> bool {
        let at = |h: &Heap| h.cells.get(&ExprId(id)).cloned();
        at(a).is_some() && at(a) == at(b)
    }

    #[test]
    fn two_heaps_sharing_a_cell_join_and_compare_over_the_others() {
        let mut base = Heap::new();
        for (id, cell) in (10..).zip(cells()) {
            base.insert(ExprId(id), cell);
        }
        let (mut one, mut two) = (base.clone(), base.clone());
        one.insert(ExprId(20), obj(1.0).get(ExprId(7)).unwrap().clone());
        two.insert(ExprId(20), obj(2.0).get(ExprId(7)).unwrap().clone());
        two.insert(ExprId(21), obj(3.0).get(ExprId(7)).unwrap().clone());
        assert!(shares(&one, &two, 10) && !shares(&one, &two, 20));
        for widen in [false, true] {
            let skipped = one.merge(&two, widen);
            let visited = one.merge(&unshared(&two), widen);
            assert!(same_heap(&skipped, &visited), "widen={widen}");
            assert!(shares(&skipped, &base, 10), "a shared cell is kept as is");
            assert!(one.leq(&skipped) && two.leq(&skipped));
        }
        assert!(
            !one.leq(&two) && !two.leq(&one),
            "20 differs, 21 is two's only"
        );
        assert_eq!(one.leq(&base), one.leq(&unshared(&base)));
        assert!(base.leq(&one) && base.leq(&unshared(&one)));
    }

    #[test]
    fn a_cell_shared_through_a_clone_stays_shared_after_a_write_elsewhere() {
        let mut first = Heap::new();
        for (id, cell) in (10..).zip(cells()) {
            first.insert(ExprId(id), cell);
        }
        let mut second = first.clone();
        // A write into the object at 11 copies that cell only.
        second.write_after(ExprId(11), |m| {
            m.write(
                Some(&"x".to_string()),
                &EnvVal::Val(StateValue::number(Interval::point(5.0))),
            )
        });
        assert!(shares(&first, &second, 10) && shares(&first, &second, 12));
        assert!(!shares(&first, &second, 11));
        for widen in [false, true] {
            let skipped = first.merge(&second, widen);
            let visited = first.merge(&unshared(&second), widen);
            assert!(same_heap(&skipped, &visited), "widen={widen}");
        }
        assert!(first.leq(&second) && !second.leq(&first));
        assert_eq!(
            second.leq(&first.join(&second)),
            unshared(&second).leq(&first.join(&second))
        );
        // Escaping a shared object copies it before marking it, and only
        // when the mark changes it: the other heap's object is not held by
        // unseen code, and one already held stays shared.
        let mut third = first.clone();
        third.escape(&Sites::closed([ExprId(11), ExprId(12)]));
        let unseen =
            |h: &Heap, id: u64| matches!(h.get(ExprId(id)), Some(HeapValue::Obj(o)) if o.unseen);
        assert!(unseen(&third, 11) && !unseen(&first, 11));
        assert!(!shares(&first, &third, 11));
        assert!(unseen(&first, 12) && shares(&first, &third, 12));
    }

    #[test]
    fn a_hand_over_across_an_escape_answers_what_a_fresh_walk_does() {
        // The object at 2 holds a setter, the closure at 1 and the object at
        // 3, which holds a setter too and is what the closure captures.
        let comp = crate::test_support::cid(0);
        let setter = |label: HookLabel| EnvVal::Val(StateValue::component_setter(comp, label));
        let mut heap = Heap::new();
        heap.insert(
            ExprId(1),
            HeapValue::Fn {
                params: vec![],
                body_cfg: Arc::new(crate::test_support::single_block_cfg(vec![])),
                captured: HashMap::new(),
                captured_locs: HashMap::from([("o".to_string(), Sites::closed([ExprId(3)]))]),
                owner: comp,
                captured_slots: HashMap::new(),
                event: false,
            },
        );
        heap.insert(
            ExprId(2),
            HeapValue::Obj(Members::exactly(HashMap::from([
                ("set".to_string(), setter(0)),
                (
                    "f".to_string(),
                    EnvVal::located(Some(Sites::closed([ExprId(1)])), StateValue::top()),
                ),
                (
                    "next".to_string(),
                    EnvVal::located(Some(Sites::closed([ExprId(3)])), StateValue::top()),
                ),
            ]))),
        );
        heap.insert(
            ExprId(3),
            HeapValue::Obj(Members::exactly(HashMap::from([(
                "set".to_string(),
                setter(1),
            )]))),
        );
        let handed = Sites::closed([ExprId(2)]);
        let sorted = |(mut setters, fns): Reach| {
            setters.sort();
            let mut sites: Vec<ExprId> = fns.iter().map(|(site, _)| *site).collect();
            sites.sort();
            (setters, sites)
        };
        let fresh = |heap: &Heap| {
            let reach = sorted(heap.reach_of(&handed));
            let mut held = heap.clone().escape(&handed);
            held.sort();
            (reach, held)
        };
        let before = fresh(&heap);
        assert_eq!(before.0, (vec![(comp, 0), (comp, 1)], vec![ExprId(1)]));
        let (reach, mut held) = heap.hand_over(&handed, true);
        held.sort();
        assert_eq!((sorted(reach.unwrap()), held), before);
        let unseen =
            |h: &Heap, id: u64| matches!(h.get(ExprId(id)), Some(HeapValue::Obj(o)) if o.unseen);
        assert!(unseen(&heap, 2) && unseen(&heap, 3));
        // An escape of a site the hand-over reached grows the escaped set and
        // changes no cell: the memo still answers, and what it answers is a
        // fresh walk's over the marked cells.
        let cells = heap.cells.clone();
        heap.escape(&Sites::closed([ExprId(3)]));
        assert!(heap.cells.ptr_eq(&cells) && heap.escaped.contains(&ExprId(3)));
        assert!(heap.hand_memo_for(&handed, true).is_some());
        let after = fresh(&heap);
        assert_eq!(after, before);
        let (reach, mut held) = heap.hand_over(&handed, true);
        held.sort();
        assert_eq!((sorted(reach.unwrap()), held), after);
        // A write into a reached object is a changed cell: no memo.
        heap.write_after(ExprId(3), |m| m.write(Some(&"set".to_string()), &setter(2)));
        assert!(heap.hand_memo_for(&handed, true).is_none());
    }

    #[test]
    fn a_handed_value_reaches_no_closure_a_closure_only_captures() {
        // The literal at 2 holds the closure at 1 (`render`), which captures
        // the closure at 3 (`handleEdit`) and the object at 4.
        let comp = crate::test_support::cid(0);
        let closure = |captured: HashMap<String, Sites>| HeapValue::Fn {
            params: vec![],
            body_cfg: Arc::new(crate::test_support::single_block_cfg(vec![])),
            captured: HashMap::new(),
            captured_locs: captured,
            owner: comp,
            captured_slots: HashMap::new(),
            event: false,
        };
        let mut heap = Heap::new();
        heap.insert(
            ExprId(1),
            closure(HashMap::from([
                ("handleEdit".to_string(), Sites::closed([ExprId(3)])),
                ("api".to_string(), Sites::closed([ExprId(4)])),
            ])),
        );
        heap.insert(ExprId(3), closure(HashMap::new()));
        heap.insert(
            ExprId(4),
            HeapValue::Obj(Members::exactly(HashMap::from([(
                "set".to_string(),
                EnvVal::Val(StateValue::component_setter(comp, 0)),
            )]))),
        );
        heap.insert(
            ExprId(2),
            HeapValue::Obj(Members::exactly(HashMap::from([(
                "render".to_string(),
                EnvVal::located(Some(Sites::closed([ExprId(1)])), StateValue::top()),
            )]))),
        );
        let (setters, fns) = heap.reach_of(&Sites::closed([ExprId(2)]));
        assert!(setters.is_empty());
        assert_eq!(fns.iter().map(|(s, _)| *s).collect::<Vec<_>>(), [ExprId(1)]);
    }
}
