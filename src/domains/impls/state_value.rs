use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use crate::ir::expr::{Expr, Prim};
use crate::ir::{ComponentId, types::HookLabel};

use super::Stability;
pub use super::bool_val::BoolVal;
pub use super::interval::Interval;
pub use super::setter_val::SetterVal;
pub use super::str_const::StrConst;

// ── StateValue ────────────────────────────────────────────────────────────────

/// Abstract JS value: pointwise product over the disjoint JS kinds (ADR-015).
///
/// JS primitive kinds are mutually exclusive (a value is never a number AND a
/// string), so the disjunctive completion of the kind sum degenerates into a
/// product: one independent slot per kind, each ⊥ when that kind is impossible.
/// `join`/`meet`/`widen` are pointwise — a cross-kind join keeps BOTH kinds
/// (`number | null`, `number | string`) instead of collapsing to ⊤, which is
/// what enables infinite-loop detection through nullable states without a
/// TypeScript hint.
#[derive(Clone, PartialEq)]
pub struct StateValue {
    /// Numeric kind — interval [lo, hi]; ⊥ = cannot be a number.
    pub num: Interval,
    /// Boolean kind.
    pub boolean: BoolVal,
    /// String kind — finite constant set, threshold-widened to ⊤.
    pub str: StrConst,
    /// Object/array/function kind — reference stability; ⊥ = not a reference.
    pub reference: Stability,
    /// `null` possible?
    pub null: bool,
    /// `undefined` possible?
    pub undef: bool,
    /// Cross-component useState setter (flat lattice with identity payload).
    pub setter: SetterVal,
    /// Residual ⊤ — kinds not modelled (symbol, bigint, …). `true` means the
    /// value may be something outside every other slot.
    pub other: bool,
}

/// Bitset of which kind slots of a [`StateValue`] are non-⊥.
///
/// The product's kind enumeration lives in exactly one place —
/// [`StateValue::populated_kinds`], whose destructuring has no `..`. Adding a
/// kind field is therefore a compile error there, not a silent omission that
/// would quietly break every "is this ⊥ / only a setter / how many kinds"
/// predicate downstream (a latent false negative). Each such predicate derives
/// from this mask instead of re-listing the eight slots.
#[derive(Clone, Copy, PartialEq, Eq)]
struct KindMask(u8);

impl KindMask {
    const NUM: u8 = 1 << 0;
    const BOOL: u8 = 1 << 1;
    const STR: u8 = 1 << 2;
    const REF: u8 = 1 << 3;
    const NULL: u8 = 1 << 4;
    const UNDEF: u8 = 1 << 5;
    const SETTER: u8 = 1 << 6;
    const OTHER: u8 = 1 << 7;

    fn is_empty(self) -> bool {
        self.0 == 0
    }
    /// Number of populated (non-⊥) kinds.
    fn count(self) -> u32 {
        self.0.count_ones()
    }
    /// Every populated kind is within `{bit}` (holds when nothing is populated).
    fn only(self, bit: u8) -> bool {
        self.0 & !bit == 0
    }
}

impl StateValue {
    /// Bitset of the non-⊥ kind slots — the single enumeration of the product's
    /// kinds. The `is bottom` / `only setter` / `only reference` / `how many
    /// kinds` predicates all read this instead of re-listing the slots.
    fn populated_kinds(&self) -> KindMask {
        let StateValue {
            num,
            boolean,
            str,
            reference,
            null,
            undef,
            setter,
            other,
        } = self;
        let mut m = 0u8;
        if !num.is_bottom() {
            m |= KindMask::NUM;
        }
        if *boolean != BoolVal::Bottom {
            m |= KindMask::BOOL;
        }
        if *str != StrConst::Bottom {
            m |= KindMask::STR;
        }
        if *reference != Stability::Bottom {
            m |= KindMask::REF;
        }
        if *null {
            m |= KindMask::NULL;
        }
        if *undef {
            m |= KindMask::UNDEF;
        }
        if *setter != SetterVal::Bottom {
            m |= KindMask::SETTER;
        }
        if *other {
            m |= KindMask::OTHER;
        }
        KindMask(m)
    }

    // ── Constructors (one per kind) ───────────────────────────────────────────

    pub fn number(i: Interval) -> Self {
        StateValue {
            num: i,
            ..Self::bottom_value()
        }
    }

    pub fn boolean(b: BoolVal) -> Self {
        StateValue {
            boolean: b,
            ..Self::bottom_value()
        }
    }

    /// String slot from a constant set (threshold-widened by `StrConst`).
    pub fn str_set(set: BTreeSet<String>) -> Self {
        StateValue {
            str: StrConst::from_set(set),
            ..Self::bottom_value()
        }
    }

    pub fn str_singleton(s: String) -> Self {
        StateValue {
            str: StrConst::singleton(s),
            ..Self::bottom_value()
        }
    }

    /// String of unknown content (string-kind ⊤).
    pub fn str_top() -> Self {
        StateValue {
            str: StrConst::Top,
            ..Self::bottom_value()
        }
    }

    pub fn reference(s: Stability) -> Self {
        StateValue {
            reference: s,
            ..Self::bottom_value()
        }
    }

    /// Any JSON value, as `JSON.parse` builds it: `null`, a boolean, a
    /// number, a string, or a new object or array (#306). A new reference
    /// where it holds an object, never a reference alone.
    pub fn json_value() -> Self {
        StateValue {
            num: Interval::top(),
            boolean: BoolVal::Top,
            str: StrConst::Top,
            reference: Stability::PerRender,
            null: true,
            ..Self::bottom_value()
        }
    }

    pub fn null() -> Self {
        StateValue {
            null: true,
            ..Self::bottom_value()
        }
    }

    pub fn undefined() -> Self {
        StateValue {
            undef: true,
            ..Self::bottom_value()
        }
    }

    pub fn component_setter(component: ComponentId, label: HookLabel) -> Self {
        StateValue {
            setter: SetterVal::one(component, label),
            ..Self::bottom_value()
        }
    }

    /// `const` version of `AbstractDomain::bottom()` usable in struct-update syntax.
    const fn bottom_value() -> Self {
        StateValue {
            num: Interval {
                lo: f64::INFINITY,
                hi: f64::NEG_INFINITY,
                is_int: true,
                may_neg_zero: false,
            },
            boolean: BoolVal::Bottom,
            str: StrConst::Bottom,
            reference: Stability::Bottom,
            null: false,
            undef: false,
            setter: SetterVal::Bottom,
            other: false,
        }
    }

    // ── Slot accessors ─────────────────────────────────────────────────────────

    /// True when every slot is ⊥ (unreachable / not yet set).
    pub fn is_bottom_value(&self) -> bool {
        self.populated_kinds().is_empty()
    }

    /// True when every slot is ⊤ — any JS value, precision lost.
    pub fn is_top_value(&self) -> bool {
        // Destructured (no `..`) so a new kind field forces this saturation
        // check to be updated too. `is_top` is about ⊤-saturation, not
        // ⊥-population, so it cannot reuse `populated_kinds`.
        let StateValue {
            num,
            boolean,
            str,
            reference,
            null,
            undef,
            setter,
            other,
        } = self;
        num.is_top()
            && *boolean == BoolVal::Top
            && *str == StrConst::Top
            && matches!(reference, Stability::Unknown | Stability::MayBeFresh)
            && *null
            && *undef
            && !setter.is_closed()
            && *other
    }

    /// The strings the value is one of, when it is surely a string of a
    /// known set; `None` when it may be anything else, or any string.
    pub fn known_strings(&self) -> Option<&Arc<BTreeSet<String>>> {
        match &self.str {
            StrConst::Set(set) if self.populated_kinds().only(KindMask::STR) => Some(set),
            _ => None,
        }
    }

    /// What `typeof` returns for this value, when exactly one answer is
    /// possible.
    ///
    /// `None` when the value spans several kinds, or when its one kind does not
    /// determine the answer: the reference slot covers objects, arrays *and*
    /// functions (`"object"` or `"function"`), and the residual `other` slot is
    /// opaque by construction. `null` is `"object"` — that is JavaScript.
    ///
    /// Derived from `populated_kinds` like every other kind predicate,
    /// so a new slot is a compile error here too.
    pub fn typeof_name(&self) -> Option<&'static str> {
        let kinds = self.populated_kinds();
        if kinds.count() != 1 {
            return None;
        }
        for (bit, name) in [
            (KindMask::NUM, "number"),
            (KindMask::BOOL, "boolean"),
            (KindMask::STR, "string"),
            (KindMask::NULL, "object"),
            (KindMask::UNDEF, "undefined"),
            (KindMask::SETTER, "function"),
        ] {
            if kinds.only(bit) {
                return Some(name);
            }
        }
        None
    }

    /// [`Self::typeof_name`] for a value whose objects are all of the kind
    /// `placed` (`"object"` or `"function"`), as the heap places them: an
    /// object or `null` is `"object"`, an object or a setter `"function"`.
    pub fn typeof_placed(&self, placed: &'static str) -> Option<&'static str> {
        let kinds = self.populated_kinds();
        let alone = match placed {
            "object" => KindMask::REF | KindMask::NULL,
            "function" => KindMask::REF | KindMask::SETTER,
            _ => return None,
        };
        (!kinds.is_empty() && kinds.only(alone)).then_some(placed)
    }

    /// Whether every value it may be is truthy (`Some(true)`) or every one
    /// falsy (`Some(false)`): the side of a truthiness guard its narrowing
    /// leaves nothing on. `None` for ⊥, which decides nothing, and for a
    /// value that may be either; `other` may be either, and a number may be
    /// `NaN` only there.
    pub fn truthiness(&self) -> Option<bool> {
        if self.is_bottom_value() {
            return None;
        }
        match (
            self.clone().narrow_truthy().is_bottom_value(),
            self.clone().narrow_falsy().is_bottom_value(),
        ) {
            (true, false) => Some(false),
            (false, true) => Some(true),
            _ => None,
        }
    }

    /// `self === other`, without a conversion: `False` when no kind of one
    /// may hold a value of the other, `True` when both are the one same
    /// primitive (`0` and `-0` included), `Top` otherwise. ⊥ and `other`
    /// decide nothing; no interval holds `NaN`.
    pub fn strict_eq(&self, other: &Self) -> BoolVal {
        if self.is_bottom_value() || other.is_bottom_value() || self.other || other.other {
            return BoolVal::Top;
        }
        let (a, b) = (self.populated_kinds(), other.populated_kinds());
        let one = |bit: u8| a.only(bit) && b.only(bit);
        let same = (one(KindMask::NUM)
            && self.num.is_point()
            && other.num.is_point()
            && self.num.lo == other.num.lo)
            || (one(KindMask::BOOL)
                && self.boolean == other.boolean
                && self.boolean != BoolVal::Top)
            || (one(KindMask::STR)
                && matches!((&self.str, &other.str),
                    (StrConst::Set(x), StrConst::Set(y)) if x.len() == 1 && x == y))
            || one(KindMask::NULL)
            || one(KindMask::UNDEF);
        if same {
            return BoolVal::True;
        }
        let objects = KindMask::REF | KindMask::SETTER;
        let meets = (!self.num.is_bottom()
            && !other.num.is_bottom()
            && self.num.lo <= other.num.hi
            && other.num.lo <= self.num.hi)
            || (self.boolean != BoolVal::Bottom
                && other.boolean != BoolVal::Bottom
                && (self.boolean == other.boolean
                    || self.boolean == BoolVal::Top
                    || other.boolean == BoolVal::Top))
            || match (&self.str, &other.str) {
                (StrConst::Bottom, _) | (_, StrConst::Bottom) => false,
                (StrConst::Set(x), StrConst::Set(y)) => !x.is_disjoint(y),
                _ => true,
            }
            || (a.0 & objects != 0 && b.0 & objects != 0)
            || (self.null && other.null)
            || (self.undef && other.undef);
        if meets { BoolVal::Top } else { BoolVal::False }
    }

    /// `self == other`, decided only where it converts nothing: between two
    /// values of one same primitive kind it is `===`; `null` and `undefined`
    /// equal each other and nothing else, `document.all` aside.
    pub fn loose_eq(&self, other: &Self) -> BoolVal {
        if self.is_bottom_value() || other.is_bottom_value() {
            return BoolVal::Top;
        }
        let (a, b) = (self.populated_kinds(), other.populated_kinds());
        let nullish = KindMask::NULL | KindMask::UNDEF;
        let never_nullish = |k: KindMask| k.0 & (nullish | KindMask::OTHER) == 0;
        if a.only(nullish) && b.only(nullish) {
            return BoolVal::True;
        }
        if (a.only(nullish) && never_nullish(b)) || (b.only(nullish) && never_nullish(a)) {
            return BoolVal::False;
        }
        if [KindMask::NUM, KindMask::BOOL, KindMask::STR]
            .into_iter()
            .any(|bit| a.only(bit) && b.only(bit))
        {
            return self.strict_eq(other);
        }
        BoolVal::Top
    }

    /// `self < other`, decided only between two numbers: no interval holds
    /// `NaN`, and no other kind is compared without a conversion.
    pub fn less_than(&self, other: &Self, or_equal: bool) -> BoolVal {
        let numbers = |v: &Self| !v.is_bottom_value() && v.populated_kinds().only(KindMask::NUM);
        if !numbers(self) || !numbers(other) {
            return BoolVal::Top;
        }
        let (a, b) = (&self.num, &other.num);
        let (surely, never) = match or_equal {
            false => (a.hi < b.lo, a.lo >= b.hi),
            true => (a.hi <= b.lo, a.lo > b.hi),
        };
        match (surely, never) {
            (true, _) => BoolVal::True,
            (_, true) => BoolVal::False,
            _ => BoolVal::Top,
        }
    }

    /// Exact setter identity, only when the value can be nothing else.
    pub fn as_setter(&self) -> Option<(&ComponentId, &HookLabel)> {
        // Only the setter slot may be populated (`as_one` still yields `None`
        // if the setter itself is ⊥/⊤).
        if self.populated_kinds().only(KindMask::SETTER) {
            self.setter.as_one()
        } else {
            None
        }
    }

    /// Every setter the value may be: a call of it may write each of them. A
    /// value two call sites bind to two setters names both (#175), and so does
    /// one that may also be something else (`c ? [setV, v] : [v, setV]`, #233)
    /// — a call of a non-function throws and a call of another function runs
    /// elsewhere, so the setters are still what the call may write. That the
    /// call surely writes one is [`Self::surely_setter`]. A setter joined with
    /// a value the analysis cannot see into is still named (#238).
    pub fn setters(&self) -> Vec<(ComponentId, HookLabel)> {
        self.setter.candidates().collect()
    }

    /// The value can only be one of [`Self::setters`]: a call of it surely
    /// writes one of them.
    pub fn surely_setter(&self) -> bool {
        self.populated_kinds().only(KindMask::SETTER) && self.setter.is_closed()
    }

    /// True when the value is exactly a per-render-fresh reference (nothing
    /// else) — a *must* fact: a new reference every render, guaranteed.
    /// `Versioned` (changes only at setter events) deliberately returns false
    /// (ADR-017).
    pub fn is_unstable_reference_only(&self) -> bool {
        self.reference == Stability::PerRender && self.populated_kinds().only(KindMask::REF)
    }

    /// True when every object the value may be is a per-render-fresh
    /// reference, and anything else it may be is not an object (`undefined`,
    /// `null`, a number, the `other` primitives — what `a && …` keeps of an
    /// opaque `a` when it is falsy): a new reference at every render where it
    /// holds an object — `a?.map(f)`, `a && a.map(f)`, `c ? [x] : undefined`.
    /// A setter is a stable function, so it rules the fact out. A *may* fact,
    /// since at a render where it is not an object it says nothing: no proof
    /// reads it, [`Self::is_unstable_reference_only`] is the must one.
    pub fn is_unstable_reference_when_object(&self) -> bool {
        self.reference == Stability::PerRender && self.setter == SetterVal::Bottom
    }

    /// True when the value may be a reference the render allocates: some arm of
    /// it is a new object, where [`Stability::Unknown`] says nothing either way.
    pub fn may_be_allocated_here(&self) -> bool {
        matches!(self.reference, Stability::PerRender | Stability::MayBeFresh)
    }

    /// True when nothing says the value is the same reference at the next
    /// render while no state moves.
    pub fn may_be_new_reference(&self) -> bool {
        !self.holds_no_reference()
            && matches!(
                self.reference,
                Stability::PerRender | Stability::MayBeFresh | Stability::Unknown
            )
    }

    /// True when the value cannot be a reference, a setter or an opaque value:
    /// only primitives, or nothing at all. It forwards no identity.
    pub fn holds_no_reference(&self) -> bool {
        self.populated_kinds()
            .only(KindMask::NUM | KindMask::BOOL | KindMask::STR | KindMask::NULL | KindMask::UNDEF)
    }

    /// True when the value can only be `null` or `undefined` (or ⊥): a value
    /// with no member, which a read or a call of throws on.
    pub fn is_nullish_only(&self) -> bool {
        self.populated_kinds()
            .only(KindMask::NULL | KindMask::UNDEF)
    }

    /// True when the value can only be a reference: `Object.is` then compares
    /// identities, and the reference's change component is the whole story of
    /// when the value differs. Anything else is compared by value.
    pub fn is_reference_only(&self) -> bool {
        !self.is_bottom_value() && self.populated_kinds().only(KindMask::REF)
    }

    /// Derive the best initial abstract value from a `useState(init)` expression.
    pub fn from_init(init: &Expr) -> Self {
        match init {
            Expr::Lit(Prim::Int(n)) => StateValue::number(Interval::point(*n as f64)),
            Expr::Lit(Prim::Float(f)) => StateValue::number(Interval::point(*f)),
            Expr::Lit(Prim::Bool(b)) => {
                StateValue::boolean(if *b { BoolVal::True } else { BoolVal::False })
            }
            Expr::Lit(Prim::String(s)) => StateValue::str_singleton(s.to_string()),
            Expr::Lit(Prim::Null) => StateValue::null(),
            Expr::Lit(Prim::Unit) => StateValue::undefined(),
            Expr::ObjectLit { .. }
            | Expr::ArrayLit { .. }
            | Expr::FnLit { .. }
            | Expr::New { .. } => StateValue::reference(Stability::PerRender),
            _ => StateValue::top(),
        }
    }

    /// Derive a `Stability` approximation from this value.
    ///
    /// Per-kind mapping combined with *motion-wins* priority: a slot known to be
    /// in motion across renders (non-point number interval, per-render-fresh
    /// reference) makes the whole value `PerRender` even if another slot is
    /// individually stable — a state that widened through `null ∪ number[0,+∞)`
    /// genuinely changes every render. (`PerRender` here is kind-agnostic: "may
    /// change every render", not necessarily a reference — ADR-017.)
    /// The residual `other` slot forces `Unknown` (an opaque value must never
    /// claim definite (in)stability), `MayBeFresh` when the value may also be
    /// a reference this render allocated (#304).
    ///
    /// Used by rules and `recompute_memo` that still reason in stability terms.
    pub fn to_stability(&self) -> Stability {
        if self.other {
            return Stability::Unknown.join(&self.reference);
        }
        let mut acc = Stability::Bottom;
        let mut in_motion = false;
        if !self.num.is_bottom() {
            // A `0` that may be `-0` is two values under `Object.is` (#208).
            if self.num.is_one_value() {
                acc = acc.join(&Stability::Stable);
            } else {
                in_motion = true;
            }
        }
        match self.boolean {
            BoolVal::Bottom => {}
            BoolVal::True | BoolVal::False => acc = acc.join(&Stability::Stable),
            BoolVal::Top => acc = acc.join(&Stability::Unknown),
        }
        match &self.str {
            StrConst::Bottom => {}
            StrConst::Set(set) if set.len() == 1 => acc = acc.join(&Stability::Stable),
            _ => acc = acc.join(&Stability::Unknown),
        }
        match &self.reference {
            Stability::PerRender => in_motion = true,
            s => acc = acc.join(s),
        }
        if self.null || self.undef {
            acc = acc.join(&Stability::Stable);
        }
        if self.setter != SetterVal::Bottom {
            // React guarantees setter identity across renders.
            acc = acc.join(&Stability::Stable);
        }
        // Each populated kind slot is individually "stable" when it holds a
        // single point, but two populated kinds are two DISTINCT concrete
        // values (`Object.is` never equates across kinds): the value can
        // transition between them (`useState<string>()` + `setX("data")` in
        // a handler → {undefined, "data"}). A cross-kind union is never
        // definitely stable.
        // `other` is already handled by the early return above, so it is ⊥ here
        // and does not inflate the count.
        if self.populated_kinds().count() >= 2 {
            acc = acc.join(&Stability::Unknown);
        }
        if in_motion {
            return Stability::PerRender;
        }
        acc
    }

    /// True if this value represents unbounded growth in the fixpoint.
    ///
    /// Used by `InfiniteLoop` to distinguish a setter that writes a bounded value
    /// (branch narrowing held the growth) from one that truly diverges:
    /// - Infinite interval bounds → numeric counter without a binding guard
    /// - Per-render reference slot → new object/function literal every render,
    ///   or at some renders (`c ? D : {}`, #304)
    /// - String ⊤ → a string that left every finite set (`s + "x"`, #173)
    /// - Residual ⊤ → precision lost, conservatively unbounded
    ///
    /// Booleans, `null`, `undefined` and setters have finite concrete sets, so
    /// their ⊤ is not growth.
    pub fn is_unbounded(&self) -> bool {
        self.unbounded_primitive().is_some()
            || matches!(self.reference, Stability::PerRender | Stability::MayBeFresh)
            || self.other
    }

    /// The primitive kinds of this value that range over infinitely many
    /// concrete values (an interval with an infinite bound, string ⊤), alone;
    /// `None` when there is none. A write of such a value may differ from
    /// the last one on every run, whatever its reference does.
    pub fn unbounded_primitive(&self) -> Option<StateValue> {
        let num = !self.num.is_bottom() && (self.num.lo.is_infinite() || self.num.hi.is_infinite());
        let str = self.str == StrConst::Top;
        (num || str).then(|| StateValue {
            num: if num {
                self.num
            } else {
                Self::bottom_value().num
            },
            str: if str { StrConst::Top } else { StrConst::Bottom },
            ..Self::bottom_value()
        })
    }

    /// The primitive kinds of this value that hold more than one concrete
    /// value (a non-point interval, a `0` that may be `-0`, either boolean,
    /// several or any strings), alone. A kind with one value, `null` and
    /// `undefined` included, is dropped: two writes of it are
    /// `Object.is`-equal.
    pub fn varying_primitives(&self) -> StateValue {
        let num_varies = !self.num.is_bottom() && !self.num_is_one_value();
        StateValue {
            num: if num_varies {
                self.num
            } else {
                Self::bottom_value().num
            },
            boolean: if self.boolean == BoolVal::Top {
                BoolVal::Top
            } else {
                BoolVal::Bottom
            },
            str: match &self.str {
                StrConst::Set(s) if s.len() == 1 => StrConst::Bottom,
                other => other.clone(),
            },
            ..Self::bottom_value()
        }
    }

    /// True if the value is one concrete value, the same on every evaluation:
    /// one kind, and within it a point number, one boolean, one string
    /// constant, `null`, `undefined`, a stable reference or one setter. Two
    /// writes of it are `Object.is`-equal, so a `0` that may be `-0` does not
    /// count (#208). ⊥ holds too: no value is ever stored.
    pub fn is_single_value(&self) -> bool {
        let kinds = self.populated_kinds();
        if kinds.is_empty() {
            return true;
        }
        if kinds.count() != 1 {
            return false;
        }
        let one_str = matches!(&self.str, StrConst::Set(s) if s.len() == 1);
        match kinds.0 {
            KindMask::NUM => self.num_is_one_value(),
            KindMask::BOOL => matches!(self.boolean, BoolVal::True | BoolVal::False),
            KindMask::STR => one_str,
            KindMask::REF => self.reference == Stability::Stable,
            KindMask::NULL | KindMask::UNDEF => true,
            KindMask::SETTER => self.setter.as_one().is_some(),
            _ => false,
        }
    }

    /// The number kind is one finite value under `Object.is`.
    fn num_is_one_value(&self) -> bool {
        self.num.is_one_value() && self.num.lo.is_finite()
    }

    /// The one member the value names used as a key (`o[k]`, `{ [k]: v }`):
    /// a single string constant, or a single non-negative integer, which
    /// names the member its decimal spelling does (#76). `None` when it may
    /// name several, or a member no constant spells.
    pub fn as_member_key(&self) -> Option<String> {
        if self.is_bottom_value() || !self.is_single_value() {
            return None;
        }
        match &self.str {
            StrConst::Set(s) => s.iter().next().cloned(),
            _ if self.num_is_one_value()
                && self.num.lo >= 0.0
                && self.num.lo.fract() == 0.0
                && self.num.lo <= f64::from(u32::MAX) =>
            {
                Some(format!("{}", self.num.lo as u64))
            }
            _ => None,
        }
    }

    /// True if `self` and `other` are provably the same concrete value,
    /// `Object.is`-equal: one and the same single value. A reference never
    /// qualifies — stability says a reference does not change, not which one
    /// it is, and two distinct stable constants are both `Stable` (#179).
    pub fn is_same_value(&self, other: &Self) -> bool {
        self == other
            && !self.is_bottom_value()
            && self.reference == Stability::Bottom
            && self.is_single_value()
    }

    /// True if the value ranges over a few primitives only: booleans,
    /// `null`/`undefined`, a finite set of string constants, a narrow integer
    /// range. A state holding such a value re-renders only when a write
    /// *changes* it (React bails out on `Object.is`-equal writes), so however
    /// often it is written, it re-renders at the rate of its transitions.
    pub fn is_finitely_valued(&self) -> bool {
        const NARROW: f64 = 16.0;
        let num_ok = self.num.is_bottom()
            || (self.num.is_int
                && self.num.lo.is_finite()
                && self.num.hi.is_finite()
                && self.num.hi - self.num.lo <= NARROW);
        num_ok
            && matches!(self.str, StrConst::Bottom | StrConst::Set(_))
            && self.reference == Stability::Bottom
            && self.setter == SetterVal::Bottom
            && !self.other
    }

    /// The reference slot's change-trace labels when it carries them
    /// (`Versioned`/`VersionedTop`), else `None`. Lets a caller preserve the
    /// version labels while degrading the value's *kind* — the recurring
    /// ADR-017 "keep Versioned labels, don't erase them via ⊤" move.
    pub fn versioned_reference(&self) -> Option<Stability> {
        match &self.reference {
            Stability::Versioned(_) | Stability::VersionedTop => Some(self.reference.clone()),
            _ => None,
        }
    }

    /// True if this value is definitively stable (won't cause a re-render).
    pub fn is_stable(&self) -> bool {
        matches!(self.to_stability(), Stability::Stable)
    }
}

// ── Debug — concise kind-union rendering (used in diagnostics via {:?}) ───────

impl fmt::Debug for StateValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_bottom_value() {
            return write!(f, "⊥");
        }
        if self.is_top_value() {
            return write!(f, "⊤");
        }
        let mut parts: Vec<String> = vec![];
        if !self.num.is_bottom() {
            if self.num.is_top() {
                parts.push("number".into());
            } else {
                parts.push(format!("number[{}, {}]", self.num.lo, self.num.hi));
            }
        }
        match self.boolean {
            BoolVal::Bottom => {}
            BoolVal::True => parts.push("true".into()),
            BoolVal::False => parts.push("false".into()),
            BoolVal::Top => parts.push("boolean".into()),
        }
        match &self.str {
            StrConst::Bottom => {}
            StrConst::Set(set) => parts.push(format!(
                "string{{{}}}",
                set.iter()
                    .map(|s| format!("{s:?}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
            StrConst::Top => parts.push("string".into()),
        }
        match &self.reference {
            Stability::Bottom => {}
            s => parts.push(format!("ref({s:?})")),
        }
        if self.null {
            parts.push("null".into());
        }
        if self.undef {
            parts.push("undefined".into());
        }
        match &self.setter {
            SetterVal::Bottom => {}
            s @ (SetterVal::Some(_) | SetterVal::Open(_)) => parts.push(format!(
                "setter({}{})",
                s.candidates()
                    .map(|(c, l)| format!("#{}#{l}", c.index()))
                    .collect::<Vec<_>>()
                    .join(","),
                if s.is_closed() { "" } else { ",…" }
            )),
            SetterVal::Top => parts.push("setter".into()),
        }
        if self.other {
            parts.push("other".into());
        }
        write!(f, "{}", parts.join("|"))
    }
}

// ── Lattice order — pointwise ─────────────────────────────────────────────────

/// Combine two per-slot orderings; `None` when slots disagree in direction.
fn merge_ord(acc: Option<Ordering>, next: Option<Ordering>) -> Option<Ordering> {
    match (acc?, next?) {
        (Ordering::Equal, x) | (x, Ordering::Equal) => Some(x),
        (Ordering::Less, Ordering::Less) => Some(Ordering::Less),
        (Ordering::Greater, Ordering::Greater) => Some(Ordering::Greater),
        _ => None,
    }
}

impl PartialOrd for StateValue {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        let mut ord = self.num.partial_cmp(&other.num);
        ord = merge_ord(ord, self.boolean.partial_cmp(&other.boolean));
        ord = merge_ord(ord, self.str.partial_cmp(&other.str));
        ord = merge_ord(ord, self.reference.partial_cmp(&other.reference));
        ord = merge_ord(ord, self.null.partial_cmp(&other.null));
        ord = merge_ord(ord, self.undef.partial_cmp(&other.undef));
        ord = merge_ord(ord, self.setter.partial_cmp(&other.setter));
        ord = merge_ord(ord, self.other.partial_cmp(&other.other));
        ord
    }
}

// ── AbstractDomain — pointwise ────────────────────────────────────────────────

use crate::domains::AbstractDomain;

impl AbstractDomain for StateValue {
    fn bottom() -> Self {
        Self::bottom_value()
    }

    fn top() -> Self {
        StateValue {
            num: Interval::top(),
            boolean: BoolVal::Top,
            str: StrConst::Top,
            reference: Stability::Unknown,
            null: true,
            undef: true,
            setter: SetterVal::unnamed(),
            other: true,
        }
    }

    fn is_bottom(&self) -> bool {
        self.is_bottom_value()
    }

    fn as_state_value(&self) -> Option<StateValue> {
        Some(self.clone())
    }

    fn from_state_value(sv: StateValue) -> Self {
        sv
    }

    /// The change labels live on the reference slot (ADR-017), so a sole
    /// versioned reference answers its labels and a single constant of any
    /// kind answers `Stable`; a value in motion, a union of kinds or an
    /// opaque value answers `Unknown` (`PerRender` is a must fact about an
    /// allocation, not a may bound on a choice).
    fn change_bound(&self) -> Stability {
        match self.to_stability() {
            Stability::Bottom => Stability::Bottom,
            Stability::Stable => Stability::Stable,
            v @ (Stability::Versioned(_) | Stability::VersionedTop) => v,
            // A reference that may be fresh is truthy whatever its identity:
            // as a choice it moves with what it is computed from.
            Stability::PerRender | Stability::Unknown | Stability::MayBeFresh => Stability::Unknown,
        }
    }

    /// Only the reference slot carries a change component today (ADR-017):
    /// a `⊥` reference is not a reference and stays `⊥`; a primitive-only
    /// value has nowhere to record the condition (#203).
    fn select_under(&self, cond: &Stability) -> Self {
        StateValue {
            reference: self.reference.under_condition(cond),
            ..self.clone()
        }
    }

    // ── Nullability narrowing (branch guards on null/undefined) ───────────────

    /// Taken `x !== null` guard: the null slot dies.
    fn narrow_drop_null(mut self) -> Self {
        self.null = false;
        self
    }

    /// Taken `x !== undefined` guard: the undef slot dies.
    fn narrow_drop_undef(mut self) -> Self {
        self.undef = false;
        self
    }

    /// Taken `x == null` guard: only null/undefined survive (`other` may hide
    /// either, so it conservatively re-enables both).
    fn narrow_keep_nullish_only(self) -> Self {
        StateValue {
            null: self.null || self.other,
            undef: self.undef || self.other,
            ..Self::bottom_value()
        }
    }

    /// Taken truthiness guard `if (x)`: excludes every falsy JS value —
    /// null, undefined, 0, "" and false. References/setters are always
    /// truthy → unchanged; `other` may hide truthy kinds → kept.
    /// (NaN is falsy too but intervals never claim to contain it.)
    fn narrow_truthy(mut self) -> Self {
        self.null = false;
        self.undef = false;
        self.num = self.num.narrow_neq(0.0);
        self.boolean = match self.boolean {
            BoolVal::False => BoolVal::Bottom,
            BoolVal::Top => BoolVal::True,
            b => b,
        };
        if let StrConst::Set(set) = &self.str
            && set.contains("")
        {
            let filtered: BTreeSet<String> =
                set.iter().filter(|s| !s.is_empty()).cloned().collect();
            self.str = StrConst::from_set(filtered); // empty set → ⊥
        }
        self
    }

    /// Falsy branch (`else` of `if (x)`, taken `if (!x)`): only falsy values
    /// survive — null, undefined, 0, "" and false. References and setters
    /// are always truthy → ⊥.
    fn narrow_falsy(mut self) -> Self {
        self.num = self.num.narrow_eq(0.0);
        self.boolean = match self.boolean {
            BoolVal::True => BoolVal::Bottom,
            BoolVal::Top => BoolVal::False,
            b => b,
        };
        self.str = match &self.str {
            StrConst::Set(set) if set.contains("") => StrConst::singleton(String::new()),
            StrConst::Top => StrConst::singleton(String::new()),
            _ => StrConst::Bottom,
        };
        self.reference = Stability::Bottom;
        self.setter = SetterVal::Bottom;
        self
    }

    // Numeric narrowing acts on the num slot; other slots kept (sound:
    // JS coercion makes e.g. `null < 5` true, so they cannot be dropped).
    fn narrow_lt(mut self, v: f64) -> Self {
        self.num = self.num.narrow_lt(v);
        self
    }
    fn narrow_leq(mut self, v: f64) -> Self {
        self.num = self.num.narrow_leq(v);
        self
    }
    fn narrow_gt(mut self, v: f64) -> Self {
        self.num = self.num.narrow_gt(v);
        self
    }
    fn narrow_geq(mut self, v: f64) -> Self {
        self.num = self.num.narrow_geq(v);
        self
    }
    fn narrow_eq(mut self, v: f64) -> Self {
        self.num = self.num.narrow_eq(v);
        self
    }
    fn narrow_neq(mut self, v: f64) -> Self {
        self.num = self.num.narrow_neq(v);
        self
    }

    fn join(&self, other: &Self) -> Self {
        StateValue {
            num: self.num.hull(&other.num),
            boolean: self.boolean.join(&other.boolean),
            str: self.str.join(&other.str),
            reference: self.reference.join(&other.reference),
            null: self.null || other.null,
            undef: self.undef || other.undef,
            setter: self.setter.join(&other.setter),
            other: self.other || other.other,
        }
    }

    fn meet(&self, other: &Self) -> Self {
        StateValue {
            num: AbstractDomain::meet(&self.num, &other.num),
            boolean: self.boolean.meet(&other.boolean),
            str: AbstractDomain::meet(&self.str, &other.str),
            reference: self.reference.meet(&other.reference),
            null: self.null && other.null,
            undef: self.undef && other.undef,
            setter: AbstractDomain::meet(&self.setter, &other.setter),
            other: self.other && other.other,
        }
    }

    fn widen(&self, other: &Self) -> Self {
        StateValue {
            num: self.num.widen(&other.num),
            boolean: self.boolean.join(&other.boolean),
            str: self.str.widen(&other.str),
            reference: self.reference.join(&other.reference),
            null: self.null || other.null,
            undef: self.undef || other.undef,
            setter: self.setter.join(&other.setter),
            other: self.other || other.other,
        }
    }

    fn widen_to(&self, other: &Self, thresholds: &[f64]) -> Self {
        StateValue {
            num: self.num.widen_to(&other.num, thresholds),
            // Non-numeric slots have no notion of a threshold → plain widen.
            ..self.widen(other)
        }
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::expr::Prim;

    fn str_singleton(s: &str) -> StateValue {
        StateValue::str_singleton(s.to_string())
    }
    fn str_pair(a: &str, b: &str) -> StateValue {
        StateValue::str_set([a.to_string(), b.to_string()].into_iter().collect())
    }
    fn num_point(v: f64) -> StateValue {
        StateValue::number(Interval::point(v))
    }

    #[test]
    fn bottom_is_least() {
        assert!(StateValue::bottom() <= num_point(0.0));
        assert!(StateValue::bottom() <= StateValue::reference(Stability::Stable));
        assert!(StateValue::bottom() <= StateValue::top());
    }

    #[test]
    fn top_is_greatest_but_for_a_fresh_reference() {
        assert!(num_point(0.0) <= StateValue::top());
        assert!(StateValue::null() <= StateValue::top());
        // `top()` is an opaque value, which no allocation of this render
        // reaches: joined with one it may be fresh (#304).
        let fresh = StateValue::reference(Stability::PerRender);
        assert!(fresh.partial_cmp(&StateValue::top()).is_none());
        let j = StateValue::top().join(&fresh);
        assert_eq!(j.reference, Stability::MayBeFresh);
        assert!(j.is_top_value());
        assert!(StateValue::top() <= j && fresh <= j);
    }

    #[test]
    fn number_join_is_hull() {
        let a = num_point(0.0);
        let b = num_point(1.0);
        assert_eq!(
            a.join(&b),
            StateValue::number(Interval {
                lo: 0.0,
                hi: 1.0,
                is_int: true,
                may_neg_zero: false
            })
        );
    }

    #[test]
    fn cross_kind_join_keeps_both_slots() {
        // The whole point of ADR-015: join(number, ref) is NOT Top anymore.
        let n = num_point(0.0);
        let r = StateValue::reference(Stability::Stable);
        let j = n.join(&r);
        assert!(!j.is_top_value());
        assert_eq!(j.num, Interval::point(0.0));
        assert_eq!(j.reference, Stability::Stable);
        assert!(!j.null && !j.other);
    }

    #[test]
    fn null_number_join_keeps_interval() {
        // The ADR-008 residual FN case: join(Null, Number) used to be Top.
        let j = StateValue::null().join(&num_point(1.0));
        assert!(j.null);
        assert_eq!(j.num, Interval::point(1.0));
        assert!(!j.is_top_value());
        // and the num slot can keep widening:
        let w = j.widen(&StateValue::null().join(&num_point(2.0)));
        assert!(w.num.hi.is_infinite());
        assert!(w.null);
    }

    #[test]
    fn number_string_join_keeps_both() {
        // let a = 10; if (c) a = "test"  →  {number, string}, not Top.
        let j = num_point(10.0).join(&str_singleton("test"));
        assert_eq!(j.num, Interval::point(10.0));
        assert_eq!(j.str, StrConst::singleton("test".to_string()));
        assert!(!j.is_top_value());
    }

    #[test]
    fn number_widen_grows_bound() {
        let a = num_point(0.0);
        let b = num_point(1.0);
        let w = a.widen(&b);
        assert_eq!(w.num.lo, 0.0);
        assert!(w.num.hi.is_infinite());
    }

    #[test]
    fn to_stability_point_is_stable() {
        assert!(num_point(42.0).is_stable());
        assert!(StateValue::null().is_stable());
        assert!(StateValue::boolean(BoolVal::True).is_stable());
    }

    #[test]
    fn to_stability_wide_interval_is_unstable() {
        assert_eq!(
            StateValue::number(Interval {
                lo: 0.0,
                hi: 5.0,
                is_int: true,
                may_neg_zero: false
            })
            .to_stability(),
            Stability::PerRender
        );
        assert_eq!(
            StateValue::reference(Stability::PerRender).to_stability(),
            Stability::PerRender
        );
    }

    #[test]
    fn to_stability_bottom_is_bottom() {
        assert_eq!(StateValue::bottom().to_stability(), Stability::Bottom);
    }

    #[test]
    fn to_stability_mixed_stable_kinds_is_unknown() {
        // null ∪ point-number: each kind is a single point, but the union
        // holds two distinct concrete values — the state can transition
        // between them (e.g. a handler sets 1 on a null-initialized slot),
        // so it is NOT definitely stable.
        let v = StateValue::null().join(&num_point(1.0));
        assert_eq!(v.to_stability(), Stability::Unknown);
    }

    #[test]
    fn is_unbounded_requires_active_num_slot() {
        // ⊥ interval has infinite sentinel bounds — must NOT count as unbounded.
        assert!(!StateValue::null().is_unbounded());
        assert!(!StateValue::bottom().is_unbounded());
        assert!(
            StateValue::number(Interval {
                lo: 0.0,
                hi: f64::INFINITY,
                is_int: true,
                may_neg_zero: false
            })
            .is_unbounded()
        );
        assert!(StateValue::top().is_unbounded());
    }

    #[test]
    fn string_top_is_unbounded_a_finite_set_is_not() {
        assert!(StateValue::str_top().is_unbounded());
        assert!(!StateValue::str_singleton("x".into()).is_unbounded());
        assert!(!StateValue::boolean(BoolVal::Top).is_unbounded());
    }

    #[test]
    fn from_init_int_gives_point_interval() {
        assert_eq!(
            StateValue::from_init(&Expr::Lit(Prim::Int(0))),
            num_point(0.0)
        );
    }

    #[test]
    fn from_init_null_gives_null() {
        assert_eq!(
            StateValue::from_init(&Expr::Lit(Prim::Null)),
            StateValue::null()
        );
    }

    #[test]
    fn from_init_object_gives_unstable_reference() {
        assert_eq!(
            StateValue::from_init(&Expr::ObjectLit {
                id: crate::ir::types::ExprId(0),
                fields: vec![],
            }),
            StateValue::reference(Stability::PerRender)
        );
    }

    #[test]
    fn from_init_string_gives_singleton() {
        let v = StateValue::from_init(&Expr::Lit(Prim::String("hello".into())));
        assert_eq!(v, str_singleton("hello"));
        assert!(v.is_stable());
    }

    // ── Narrowing ─────────────────────────────────────────────────────────────

    #[test]
    fn interval_narrow_lt_caps_hi() {
        // Proven-integer interval: `< 10` tightens to `≤ 9` (ADR-014). A float
        // interval would keep 10 — covered in interval.rs's integrality tests.
        let i = Interval {
            lo: 0.0,
            hi: f64::INFINITY,
            is_int: true,
            may_neg_zero: false,
        };
        let n = i.narrow_lt(10.0);
        assert_eq!(n.lo, 0.0);
        assert_eq!(n.hi, 9.0);
    }

    #[test]
    fn interval_narrow_geq_lifts_lo() {
        let i = Interval {
            lo: 0.0,
            hi: f64::INFINITY,
            is_int: true,
            may_neg_zero: false,
        };
        let n = i.narrow_geq(10.0);
        assert_eq!(n.lo, 10.0);
        assert!(n.hi.is_infinite());
    }

    #[test]
    fn interval_narrow_eq_in_range_gives_point() {
        let i = Interval {
            lo: 0.0,
            hi: 5.0,
            is_int: true,
            may_neg_zero: false,
        };
        assert_eq!(i.narrow_eq(3.0), Interval::point(3.0));
    }

    #[test]
    fn interval_narrow_eq_out_of_range_gives_bottom() {
        let i = Interval {
            lo: 0.0,
            hi: 5.0,
            is_int: true,
            may_neg_zero: false,
        };
        assert!(i.narrow_eq(7.0).is_bottom());
    }

    #[test]
    fn state_value_narrow_lt_on_number() {
        let v = StateValue::number(Interval {
            lo: 0.0,
            hi: f64::INFINITY,
            is_int: true,
            may_neg_zero: false,
        });
        let n = v.narrow_lt(10.0);
        assert_eq!(
            n,
            StateValue::number(Interval {
                lo: 0.0,
                hi: 9.0,
                is_int: true,
                may_neg_zero: false
            })
        );
    }

    #[test]
    fn state_value_narrow_keeps_other_slots() {
        // {null, number[0,+∞)} narrowed by < 10 keeps null (JS coercion: null < 10).
        let v = StateValue::null().join(&StateValue::number(Interval {
            lo: 0.0,
            hi: f64::INFINITY,
            is_int: true,
            may_neg_zero: false,
        }));
        let n = v.narrow_lt(10.0);
        assert!(n.null);
        assert_eq!(
            n.num,
            Interval {
                lo: 0.0,
                hi: 9.0,
                is_int: true,
                may_neg_zero: false
            }
        );
    }

    #[test]
    fn nullability_narrowing_drop_null() {
        let v = StateValue::null().join(&num_point(5.0));
        let n = v.narrow_drop_null();
        assert!(!n.null);
        assert_eq!(n.num, Interval::point(5.0));
    }

    #[test]
    fn nullability_narrowing_keep_nullish_only() {
        let v = StateValue::null().join(&num_point(5.0));
        let n = v.narrow_keep_nullish_only();
        assert_eq!(n, StateValue::null());
        // A value that cannot be nullish narrows to ⊥.
        assert!(num_point(5.0).narrow_keep_nullish_only().is_bottom());
        // `other` may hide null/undefined → conservatively kept.
        let t = StateValue::top().narrow_keep_nullish_only();
        assert!(t.null && t.undef && t.num.is_bottom());
    }

    #[test]
    fn nullability_narrowing_nullish() {
        let v = StateValue::null()
            .join(&StateValue::undefined())
            .join(&num_point(1.0));
        let truthy = v.clone().narrow_truthy();
        assert!(!truthy.null && !truthy.undef);
        assert_eq!(truthy.num, Interval::point(1.0));
        let kept = v.narrow_keep_nullish_only();
        assert!(kept.null && kept.undef);
        assert!(kept.num.is_bottom());
    }

    #[test]
    fn truthiness_narrowing_excludes_falsy_values() {
        // {null, 0, "", false, ref} — the truthy branch keeps only the ref.
        let v = StateValue::null()
            .join(&num_point(0.0))
            .join(&StateValue::str_singleton(String::new()))
            .join(&StateValue::boolean(BoolVal::False))
            .join(&StateValue::reference(Stability::Stable));
        let t = v.narrow_truthy();
        assert!(!t.null);
        assert!(t.num.is_bottom(), "point 0 is falsy → num slot dies");
        assert_eq!(t.str, StrConst::Bottom, "\"\" is falsy → str slot dies");
        assert_eq!(t.boolean, BoolVal::Bottom, "false is falsy");
        assert_eq!(t.reference, Stability::Stable, "references are truthy");
        // Wide interval and Top boolean survive (partially truthy).
        let w = StateValue::number(Interval {
            lo: 0.0,
            hi: 5.0,
            is_int: true,
            may_neg_zero: false,
        })
        .join(&StateValue::boolean(BoolVal::Top));
        let tw = w.narrow_truthy();
        assert_eq!(
            tw.num,
            Interval {
                lo: 0.0,
                hi: 5.0,
                is_int: true,
                may_neg_zero: false
            },
            "can't split [0,5]"
        );
        assert_eq!(tw.boolean, BoolVal::True, "truthy boolean must be true");
    }

    #[test]
    fn falsy_narrowing_keeps_only_falsy_values() {
        // {null, [0,5], "a"|"" , Top-bool, ref} — falsy branch.
        let v = StateValue::null()
            .join(&StateValue::number(Interval {
                lo: 0.0,
                hi: 5.0,
                is_int: true,
                may_neg_zero: false,
            }))
            .join(&StateValue::str_set(
                ["a".to_string(), String::new()].into_iter().collect(),
            ))
            .join(&StateValue::boolean(BoolVal::Top))
            .join(&StateValue::reference(Stability::PerRender));
        let f = v.narrow_falsy();
        assert!(f.null);
        assert_eq!(f.num, Interval::point(0.0), "only 0 is a falsy number");
        assert_eq!(
            f.str,
            StrConst::singleton(String::new()),
            "only \"\" is a falsy string"
        );
        assert_eq!(f.boolean, BoolVal::False);
        assert_eq!(f.reference, Stability::Bottom, "references are never falsy");
        // A truthy-only value narrows to ⊥ on the falsy branch.
        assert!(
            StateValue::reference(Stability::PerRender)
                .join(&num_point(3.0))
                .narrow_falsy()
                .is_bottom()
        );
    }

    // ── StrConst ──────────────────────────────────────────────────────────────

    #[test]
    fn str_singleton_is_stable() {
        assert!(str_singleton("dark").is_stable());
    }

    #[test]
    fn str_multi_is_not_stable() {
        assert!(!str_pair("light", "dark").is_stable());
    }

    #[test]
    fn str_join_same_singleton_idempotent() {
        let a = str_singleton("x");
        assert_eq!(a.join(&str_singleton("x")), str_singleton("x"));
    }

    #[test]
    fn str_join_two_singletons_gives_pair() {
        let j = str_singleton("light").join(&str_singleton("dark"));
        assert_eq!(j, str_pair("dark", "light"));
    }

    #[test]
    fn str_join_with_str_top_gives_str() {
        let j = str_singleton("x").join(&StateValue::str_top());
        assert_eq!(j, StateValue::str_top());
    }

    #[test]
    fn str_join_beyond_threshold_widens_to_str() {
        let mut v = str_singleton("a");
        for c in ["b", "c", "d", "e"] {
            v = v.join(&str_singleton(c));
        }
        assert_eq!(v, StateValue::str_top());
    }

    #[test]
    fn str_partial_ord_subset() {
        let single = str_singleton("a");
        let pair = str_pair("a", "b");
        assert_eq!(single.partial_cmp(&pair), Some(Ordering::Less));
        assert!(single <= StateValue::str_top());
    }

    #[test]
    fn str_meet_gives_intersection() {
        let a = str_pair("x", "y");
        let b = str_pair("y", "z");
        let m = a.meet(&b);
        assert_eq!(m, str_singleton("y"));
    }

    // ── Pointwise order ───────────────────────────────────────────────────────

    #[test]
    fn mixed_direction_slots_are_incomparable() {
        // a has a wider num slot, b has a wider str slot → incomparable.
        let a = StateValue::number(Interval {
            lo: 0.0,
            hi: 5.0,
            is_int: true,
            may_neg_zero: false,
        });
        let b = num_point(1.0).join(&str_singleton("s"));
        assert!(a.partial_cmp(&b).is_none());
    }

    #[test]
    fn join_is_upper_bound() {
        let a = StateValue::null().join(&num_point(1.0));
        let b = str_singleton("x");
        let j = a.join(&b);
        assert!(a <= j);
        assert!(b <= j);
    }

    // ── ComponentSetter (setter slot) ─────────────────────────────────────────

    fn cs(comp: &str, label: usize) -> StateValue {
        StateValue::component_setter(crate::test_support::named(comp), label)
    }

    #[test]
    fn component_setter_is_stable() {
        assert!(cs("Foo", 0).is_stable());
        assert_ne!(cs("Foo", 0).to_stability(), Stability::PerRender);
        assert!(!cs("Foo", 0).is_unbounded());
        assert!(!cs("Foo", 0).is_bottom());
    }

    #[test]
    fn component_setter_to_stability_is_stable() {
        assert_eq!(cs("Foo", 0).to_stability(), Stability::Stable);
    }

    #[test]
    fn component_setter_join_same_is_identity() {
        assert_eq!(cs("Foo", 0).join(&cs("Foo", 0)), cs("Foo", 0));
    }

    #[test]
    fn component_setter_join_different_keeps_both_stays_stable() {
        // Joining distinct setters keeps both candidates — still Stable, no
        // longer one exact identity.
        for j in [
            cs("Foo", 0).join(&cs("Bar", 0)),
            cs("Foo", 0).join(&cs("Foo", 1)),
        ] {
            assert_eq!(j.setters().len(), 2);
            assert!(j.as_setter().is_none());
            assert_eq!(j.to_stability(), Stability::Stable);
        }
    }

    #[test]
    fn component_setter_join_with_ref_keeps_both_slots() {
        let j = cs("Foo", 0).join(&StateValue::reference(Stability::Stable));
        assert_eq!(j.setter, SetterVal::one(crate::test_support::cid(0), 0));
        assert_eq!(j.reference, Stability::Stable);
        // Mixed with a reference → no longer an exact setter, still one a
        // call may write (#233).
        assert!(j.as_setter().is_none());
        assert!(!j.surely_setter());
        assert_eq!(j.setters(), vec![(crate::test_support::cid(0), 0)]);
        // Two populated kinds = two distinct possible values → not
        // definitely stable (cross-kind union rule).
        assert_eq!(j.to_stability(), Stability::Unknown);
    }

    #[test]
    fn component_setter_join_with_unstable_ref_is_unstable() {
        // Motion-wins: the unstable reference slot dominates the stable setter.
        let j = cs("Foo", 0).join(&StateValue::reference(Stability::PerRender));
        assert_eq!(j.to_stability(), Stability::PerRender);
    }

    #[test]
    fn nullable_widened_number_is_unstable() {
        // {null ∪ number[0,+∞)} — a widened nullable counter changes every
        // render; motion-wins must report Unstable (this is what lets
        // `all_deps_provably_stable` see through `useState(null)` counters).
        let v = StateValue::null().join(&StateValue::number(Interval {
            lo: 0.0,
            hi: f64::INFINITY,
            is_int: true,
            may_neg_zero: false,
        }));
        assert_eq!(v.to_stability(), Stability::PerRender);
        // Top stays Unknown: opaque values never claim definite instability.
        assert_eq!(StateValue::top().to_stability(), Stability::Unknown);
    }

    #[test]
    fn component_setter_join_with_top_gives_top() {
        let j = cs("Foo", 0).join(&StateValue::top());
        assert!(j.is_top_value());
        // ⊤ does not erase the setter it is joined with (#238): a call may
        // write it, not surely.
        assert_eq!(j.setters(), vec![(crate::test_support::named("Foo"), 0)]);
        assert!(!j.surely_setter());
    }

    #[test]
    fn component_setter_join_with_bottom_gives_self() {
        assert_eq!(cs("Foo", 0).join(&StateValue::bottom()), cs("Foo", 0));
    }

    #[test]
    fn component_setter_as_setter_extracts_payload() {
        let v = cs("Foo", 3);
        assert_eq!(v.as_setter(), Some((&crate::test_support::cid(0), &3)));
        // Bottom / Top / mixed values expose no exact setter.
        assert!(StateValue::bottom().as_setter().is_none());
        assert!(StateValue::top().as_setter().is_none());
    }

    #[test]
    fn different_component_setters_incomparable() {
        assert!(cs("Foo", 0).partial_cmp(&cs("Bar", 0)).is_none());
    }

    #[test]
    fn component_setter_meet_same_is_identity() {
        assert_eq!(cs("Foo", 0).meet(&cs("Foo", 0)), cs("Foo", 0));
    }

    #[test]
    fn component_setter_meet_different_is_bottom() {
        assert!(cs("Foo", 0).meet(&cs("Bar", 0)).is_bottom());
    }

    #[test]
    fn component_setter_widen_same_is_identity() {
        assert_eq!(cs("Foo", 0).widen(&cs("Foo", 0)), cs("Foo", 0));
    }

    #[test]
    fn component_setter_as_state_value_roundtrip() {
        use crate::domains::AbstractDomain;
        let sv = cs("Foo", 0);
        assert_eq!(sv.as_state_value(), Some(sv.clone()));
        assert_eq!(StateValue::from_state_value(sv.clone()), sv);
    }

    // ── is_unstable_reference_only ────────────────────────────────────────────

    #[test]
    fn unstable_reference_only_detection() {
        assert!(StateValue::reference(Stability::PerRender).is_unstable_reference_only());
        assert!(!StateValue::reference(Stability::Stable).is_unstable_reference_only());
        assert!(!StateValue::top().is_unstable_reference_only());
        assert!(
            !StateValue::reference(Stability::PerRender)
                .join(&StateValue::null())
                .is_unstable_reference_only()
        );
    }

    #[test]
    fn unstable_reference_when_object_detection() {
        let fresh = StateValue::reference(Stability::PerRender);
        for v in [
            fresh.clone(),
            fresh.join(&StateValue::undefined()),
            fresh.join(&StateValue::null()),
            fresh.join(&StateValue::number(Interval::point(0.0))),
            // `a && a.map(f)` with an opaque `a`: its falsy part, or a fresh array.
            fresh.join(&StateValue::top().narrow_falsy()),
        ] {
            assert!(v.is_unstable_reference_when_object(), "{v:?}");
        }
        for v in [
            StateValue::top(),
            StateValue::undefined(),
            fresh.join(&StateValue::reference(Stability::Stable)),
            fresh.join(&cs("Foo", 0)),
        ] {
            assert!(!v.is_unstable_reference_when_object(), "{v:?}");
        }
        // Not the must fact: the joins with a primitive are not "every render".
        assert!(
            !fresh
                .join(&StateValue::undefined())
                .is_unstable_reference_only()
        );
    }

    // ── Debug rendering ───────────────────────────────────────────────────────

    #[test]
    fn debug_renders_kind_union() {
        let v = StateValue::null().join(&num_point(1.0));
        assert_eq!(format!("{v:?}"), "number[1, 1]|null");
        assert_eq!(format!("{:?}", StateValue::bottom()), "⊥");
        assert_eq!(format!("{:?}", StateValue::top()), "⊤");
    }
}
