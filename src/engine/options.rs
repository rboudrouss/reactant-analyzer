//! What the options a library hook is called with may hold (#296).
//!
//! The reading is syntactic: an object is what its literal writes. That is
//! the object the hook receives only when nothing else of the body can reach
//! it in between, which is what [`OptionScope`] answers for a name.

use std::collections::{HashMap, HashSet};

use crate::ir::{
    bindings::local_bindings,
    cfg::{CFG, Terminator},
    expr::{BinOp, Expr, SPREAD_KEY_PREFIX, is_synthetic_key},
    hooks::{DepsArg, HookEntry},
    stmt::{MemberKey, Stmt},
};

/// A name, or one member of the object it holds. [`ANY`]: some member.
type Place<'e> = (&'e str, Option<&'e str>);

const ANY: &str = "*";

/// The names of one body, and the objects of theirs that may no longer be
/// what their literal writes: every one handed to a call, stored, written
/// through or called a method of, under its own name or another.
#[derive(Default)]
pub(crate) struct OptionScope<'e> {
    bindings: HashMap<&'e str, Vec<&'e Expr>>,
    reached: HashSet<Place<'e>>,
    renames: Vec<(&'e str, Place<'e>)>,
    /// The body reads its `arguments`, which hold what its parameters do.
    arguments: bool,
}

impl<'e> OptionScope<'e> {
    pub(crate) fn of(body: &'e CFG) -> Self {
        Self::of_hook_call(body, &[], None)
    }

    /// The scope of the call `hooks[at]`, in the render `body`.
    pub(crate) fn of_hook_call(body: &'e CFG, hooks: &'e [HookEntry], at: Option<usize>) -> Self {
        let mut scope = Self {
            bindings: local_bindings(body),
            ..Self::default()
        };
        scope.body(body, true);
        for (i, hook) in hooks.iter().enumerate() {
            match hook {
                HookEntry::Custom { args, .. } if Some(i) == at => {
                    args.iter().for_each(|a| scope.received(a));
                }
                _ => scope.hook(hook),
            }
        }
        scope.follow_renames();
        scope
    }

    fn bound(&self, v: &str) -> &[&'e Expr] {
        self.bindings.get(v).map_or(&[], Vec::as_slice)
    }

    fn may_be_changed(&self, v: &str, member: Option<&str>) -> bool {
        self.arguments
            || self.reached.contains(&(v, None))
            || member.is_some_and(|m| {
                self.reached.contains(&(v, Some(m))) || self.reached.contains(&(v, Some(ANY)))
            })
    }

    fn body(&mut self, body: &'e CFG, own: bool) {
        for block in body.blocks.values() {
            for stmt in &block.stmts {
                match stmt {
                    Stmt::Let { var, rhs, .. } => self.bind(var, rhs),
                    Stmt::Assign { var, rhs, .. } => {
                        if !own {
                            self.reached.insert((var, None));
                        }
                        self.bind(var, rhs);
                    }
                    Stmt::MemberWrite { obj, key, rhs, .. } => {
                        self.escapes(obj);
                        if let MemberKey::Index(i) = key {
                            self.read(i);
                        }
                        self.escapes(rhs);
                    }
                    Stmt::ExprStmt(e, _) => self.read(e),
                }
            }
            match &block.term {
                Terminator::Branch { cond, .. } => self.read(cond),
                Terminator::Return(e, _) if own && place(e).is_some() => {}
                Terminator::Return(e, _) => self.escapes(e),
                Terminator::Jump(_) | Terminator::Unreachable => {}
            }
        }
    }

    fn hook(&mut self, hook: &'e HookEntry) {
        match hook {
            HookEntry::State { init, reducer, .. } => {
                self.escapes(init);
                reducer.iter().for_each(|r| self.escapes(r));
            }
            HookEntry::Ref { init, .. } => self.escapes(init),
            HookEntry::Custom { args, .. } => args.iter().for_each(|a| self.escapes(a)),
            HookEntry::Effect { body_cfg, deps, .. }
            | HookEntry::Memo { body_cfg, deps, .. }
            | HookEntry::Callback { body_cfg, deps, .. } => {
                self.body(body_cfg, false);
                match deps {
                    DepsArg::Absent => {}
                    DepsArg::Opaque(e) => self.escapes(e),
                    DepsArg::List(l) => l.elems.iter().for_each(|e| self.read(e)),
                }
            }
            HookEntry::Handler { body_cfg, .. } => self.body(body_cfg, false),
        }
    }

    /// An argument of the hook call itself, which reads its options and
    /// changes none.
    fn received(&mut self, e: &'e Expr) {
        match e.peel_ts() {
            Expr::ObjectLit { fields, .. } => fields.iter().for_each(|(k, v)| {
                if k.starts_with(SPREAD_KEY_PREFIX) {
                    self.received(v);
                } else {
                    self.escapes(v);
                }
            }),
            e if place(e).is_some() => {}
            e => self.escapes(e),
        }
    }

    fn bind(&mut self, var: &'e str, rhs: &'e Expr) {
        if let Some(from) = place(rhs) {
            self.renames.push((var, from));
            return;
        }
        match rhs.peel_ts() {
            Expr::BinOp { lhs, rhs, .. } => {
                self.bind(var, lhs);
                self.bind(var, rhs);
            }
            e => self.escapes(e),
        }
    }

    /// `e` is evaluated and only tested or dropped.
    fn read(&mut self, e: &'e Expr) {
        match e.peel_ts() {
            Expr::Var(_) => {}
            Expr::FieldAccess { obj, .. } => self.read(obj),
            Expr::IndexAccess { arr, idx } => {
                self.read(arr);
                self.read(idx);
            }
            Expr::UnaryOp { arg, .. } => self.read(arg),
            Expr::BinOp { lhs, rhs, op } if !matches!(op, BinOp::InstanceOf) => {
                self.read(lhs);
                self.read(rhs);
            }
            e => self.escapes(e),
        }
    }

    /// The value of `e` goes where the body does not say what becomes of it.
    fn escapes(&mut self, e: &'e Expr) {
        if let Some(place) = place(e) {
            self.reached.insert(place);
            return;
        }
        match e.peel_ts() {
            Expr::FnLit { body_cfg, .. } => self.body(body_cfg, false),
            Expr::Arguments { .. } => self.arguments = true,
            Expr::UnaryOp { .. } => self.read(e),
            Expr::ObjectLit { fields, .. } => fields.iter().for_each(|(k, v)| match place(v) {
                // A copy: the members it shares, not the object.
                Some((root, _)) if k.starts_with(SPREAD_KEY_PREFIX) => {
                    self.reached.insert((root, Some(ANY)));
                }
                _ => self.escapes(v),
            }),
            // The receiver is the method's `this`.
            Expr::Call { fn_, args, .. } | Expr::New { fn_, args, .. } => {
                match fn_.peel_ts() {
                    Expr::FieldAccess { obj, .. } => self.escapes(obj),
                    Expr::IndexAccess { arr, idx } => {
                        self.escapes(arr);
                        self.read(idx);
                    }
                    f => self.escapes(f),
                }
                args.iter().for_each(|a| self.escapes(a));
            }
            e => e.for_each_child(&mut |c| self.escapes(c)),
        }
    }

    /// Two names of one object: what reaches it through either does.
    fn follow_renames(&mut self) {
        loop {
            let mut more: Vec<Place<'e>> = Vec::new();
            for &(to, (from, member)) in &self.renames {
                for &(v, m) in &self.reached {
                    if v == to {
                        more.push((from, member.or(m)));
                    }
                    if v == from {
                        match (member, m) {
                            (None, m) => more.push((to, m)),
                            (Some(a), Some(b)) if a != b && b != ANY && a != ANY => {}
                            (Some(_), _) => more.push((to, None)),
                        }
                    }
                }
            }
            let before = self.reached.len();
            self.reached.extend(more);
            if self.reached.len() == before {
                return;
            }
        }
    }
}

/// The name `e` reads, or the member of it the chain `e` goes through first.
fn place(e: &Expr) -> Option<Place<'_>> {
    match e.peel_ts() {
        Expr::Var(v) => Some((v, None)),
        Expr::FieldAccess { obj, field } => {
            let (root, first) = place(obj)?;
            Some((root, first.or(Some(field))))
        }
        Expr::IndexAccess { arr, idx } if matches!(idx.peel_ts(), Expr::Lit(_) | Expr::Var(_)) => {
            let (root, first) = place(arr)?;
            Some((root, first.or(Some(ANY))))
        }
        _ => None,
    }
}

/// May one of `args`, a library hook call's arguments from the `from`-th on,
/// carry an option named in `keys`? A spread anywhere may. Fails closed: a
/// value it cannot read may. A literal, a function, an array literal and an
/// object literal whose own keys name none of them (no spread, no computed
/// key) carry none; a name, what any binding of it does, as long as nothing
/// else reaches the object; a name no binding of the component gives,
/// nothing only when it is a function of the program — the fetcher SWR reads
/// a function argument as, never its options; a spread, a member of a
/// literal and a call the reader follows ([`carries`]), what they hold.
pub(crate) fn options_may_carry<'e>(
    args: &'e [Expr],
    from: usize,
    keys: &[&str],
    scope: &OptionScope<'e>,
    names: &dyn OptionNames,
) -> bool {
    args.iter().any(|a| matches!(a.peel_ts(), Expr::Spread(_)))
        || args
            .iter()
            .skip(from)
            .any(|a| carries(a, keys, scope, names, 8))
}

/// What [`options_may_carry`] knows of a name no binding of the body gives.
pub(crate) trait OptionNames {
    /// Is the free name `v` a function of the program?
    fn function(&self, v: &str) -> bool;
    /// May what a call of the free name `v` with `args` returns carry one of
    /// `keys`? `None`: no callee the reader follows.
    fn call<'x>(
        &self,
        v: &str,
        args: &'x [Expr],
        keys: &[&str],
        scope: &OptionScope<'x>,
        depth: usize,
    ) -> Option<bool>;
}

/// May the value `e` carry an option named in `keys`? An object literal
/// carries what it names and what it spreads; a call, what the callee
/// returns when the reader follows it (a program function, a package's
/// identity helper); anything else it cannot read may.
pub(crate) fn carries<'x>(
    e: &'x Expr,
    keys: &[&str],
    scope: &OptionScope<'x>,
    names: &dyn OptionNames,
    depth: usize,
) -> bool {
    if depth == 0 {
        return true;
    }
    match e.peel_ts() {
        Expr::Lit(_) | Expr::FnLit { .. } | Expr::ArrayLit { .. } | Expr::UnaryOp { .. } => false,
        Expr::ObjectLit { fields, .. } => fields.iter().any(|(k, v)| {
            if k.starts_with(SPREAD_KEY_PREFIX) {
                carries(v, keys, scope, names, depth - 1)
            } else {
                is_synthetic_key(k) || keys.contains(&k.as_str())
            }
        }),
        Expr::BinOp { lhs, rhs, .. } => {
            carries(lhs, keys, scope, names, depth - 1)
                || carries(rhs, keys, scope, names, depth - 1)
        }
        Expr::Var(v) => match scope.bound(v) {
            [] => !names.function(v),
            some => some.iter().any(|r| {
                scope.may_be_changed(v, None) && is_object(r)
                    || carries(r, keys, scope, names, depth - 1)
            }),
        },
        Expr::Call { fn_, args, .. } => match fn_.peel_ts() {
            Expr::Var(v) if scope.bound(v).is_empty() => {
                names.call(v, args, keys, scope, depth - 1).unwrap_or(true)
            }
            _ => true,
        },
        Expr::FieldAccess { obj, field } => {
            member_carries(obj, field, keys, scope, names, depth - 1)
        }
        _ => true,
    }
}

/// May member `field` of `obj` carry one of `keys`? Only a literal is read
/// (a destructured parameter and its default): what it holds there, if
/// anything; any other value may.
fn member_carries<'x>(
    obj: &'x Expr,
    field: &str,
    keys: &[&str],
    scope: &OptionScope<'x>,
    names: &dyn OptionNames,
    depth: usize,
) -> bool {
    if depth == 0 {
        return true;
    }
    match obj.peel_ts() {
        Expr::Var(v) => match scope.bound(v) {
            [] => true,
            some => some.iter().any(|r| {
                scope.may_be_changed(v, Some(field)) && is_object(r)
                    || member_carries(r, field, keys, scope, names, depth - 1)
            }),
        },
        Expr::ObjectLit { fields, .. } => fields.iter().any(|(k, v)| {
            if k == field {
                carries(v, keys, scope, names, depth - 1)
            } else {
                is_synthetic_key(k)
            }
        }),
        Expr::Lit(_) => false,
        _ => true,
    }
}

/// Is `e` an object of its own, which a write may change under its name? A
/// rename is not: what reaches the object reaches the name it renames too.
fn is_object(e: &Expr) -> bool {
    match e.peel_ts() {
        Expr::ObjectLit { .. } | Expr::ArrayLit { .. } | Expr::Call { .. } => true,
        Expr::BinOp { lhs, rhs, .. } => is_object(lhs) || is_object(rhs),
        _ => false,
    }
}
