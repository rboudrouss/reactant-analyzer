/// Flat lattice for the boolean slot of `StateValue`: `⊥ < {True, False} < ⊤`,
/// with `True`/`False` incomparable. Lattice ops via the `flat_lattice!` macro.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoolVal {
    /// ⊥ unreachable.
    Bottom,
    True,
    False,
    /// ⊤ may be either.
    Top,
}

flat_lattice!(BoolVal, bottom = Bottom, top = Top);

impl From<bool> for BoolVal {
    fn from(b: bool) -> Self {
        if b { BoolVal::True } else { BoolVal::False }
    }
}

impl std::ops::Not for BoolVal {
    type Output = Self;

    fn not(self) -> Self {
        match self {
            BoolVal::True => BoolVal::False,
            BoolVal::False => BoolVal::True,
            other => other,
        }
    }
}
