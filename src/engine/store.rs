//! The store (#298, ADR-046): every library store and the URL together are
//! one program-wide pseudo-slot, [`STORE_SLOT`], owned by
//! [`ComponentId::STORE`] — a slot no component of the program owns. A
//! [`SummaryValue::Held`] hook result, or such a member of a shaped one,
//! reads it (`render_deps::Source::Store`, a versioned trigger row); a call
//! that writes it is a may-write row of the slot-writer relation with
//! `owner: Some(ComponentId::STORE)` (`setters::collect_slot_writers`), a
//! foreign write the graph never kills.
//!
//! Which calls write the store is decided here, but for one reading of the
//! walk's own: a call in a body another component built through a name of
//! its builder (`setters`, #508). The writers are the visible movers: a
//! value a summary names a [`SummaryValue::StoreWriter`], a member of one or
//! of a shaped hook result, through the bindings and the object literals
//! they hold; a bare `navigate` / `redirect`; a router, history, navigation
//! or location method that changes the URL, under `window` or `document`
//! too; a TanStack Query client's writing method under its name; a write of
//! a `location` member; a `<Navigate/>` / `<Redirect/>` element. A call the
//! analysis cannot see into is assumed not to write the store, the
//! assumption the convergence proof already made of it (#161,
//! `docs/limitations.md`). A writer handed on as a value (`escape`) is the
//! one place the rows miss, which `churn` reads as a write after any write.
//!
//! The forms are read at two widths (`Forms`). A row claims a write, so it
//! reads `window` and `document` only through their `location`, `history` or
//! `navigation`: `document.title = …` moves no URL. The convergence proof's
//! veto keeps #161's reading, any listed method or member write under them:
//! narrowing it removes findings, and is measured on its own.

use std::collections::HashMap;

use crate::ir::{
    ComponentId, QualifiedSlot,
    bindings::local_bindings,
    cfg::CFG,
    expr::{Expr, MarkerVal, Prim, SummaryValue, is_synthetic_key, members_after_last_spread},
    stmt::{MemberKey, Stmt},
    types::Var,
};

/// The store: one slot for every library store and the URL.
pub const STORE_SLOT: QualifiedSlot = (ComponentId::STORE, 0);

/// How wide the syntactic forms are read (module doc).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Forms {
    /// What a row claims: `window` and `document` only through their
    /// `location`, `history` or `navigation`.
    Row,
    /// #161's veto: anything listed under `window` or `document`.
    Veto,
}

/// The names whose listed methods change the URL.
const ROUTERS: &[&str] = &["router", "history", "navigation", "location"];
/// The globals that carry them (`window.history.pushState(…)`).
const GLOBALS: &[&str] = &["window", "document"];
const METHODS: &[&str] = &[
    "push",
    "replace",
    "navigate",
    "assign",
    "reload",
    "pushState",
    "replaceState",
    "back",
    "forward",
    "go",
];
const BARE: &[&str] = &["navigate", "redirect"];
/// The methods of a TanStack Query client that write its caches or the
/// options its queries read (the `useQueryClient` table of
/// `registry::summary`), read by name off any receiver: a client reaches
/// the program outside the hook too (a module's, a loader's argument), and
/// the method name is what every path to it keeps (#296).
const CLIENT_METHODS: &[&str] = &[
    "setQueryData",
    "setQueriesData",
    "removeQueries",
    "resetQueries",
    "cancelQueries",
    "invalidateQueries",
    "refetchQueries",
    "ensureQueryData",
    "ensureInfiniteQueryData",
    "fetchQuery",
    "prefetchQuery",
    "fetchInfiniteQuery",
    "prefetchInfiniteQuery",
    "resumePausedMutations",
    "getQueryCache",
    "getMutationCache",
    "setDefaultOptions",
    "setQueryDefaults",
    "setMutationDefaults",
];
/// A client method whose name many receivers share: read off a name no
/// scope of the component binds (a module's or an imported client) only.
const FREE_CLIENT_METHODS: &[&str] = &["clear"];
const ELEMENTS: &[&str] = &["Navigate", "Redirect"];

/// What a name may be bound to where a call is read: every right-hand side
/// the caller's scopes give it.
pub(crate) type Bound<'e, 'b> = &'b dyn Fn(&str) -> Vec<&'e Expr>;

/// The outermost scope a mover's name is read in, for a component whose
/// render is `render`: what the render binds, and the package imports a
/// summary names a store writer (`exports`, #499).
pub(crate) fn bindings<'e>(
    render: &'e CFG,
    exports: &'e HashMap<Var, Expr>,
) -> HashMap<&'e str, Vec<&'e Expr>> {
    let mut out = local_bindings(render);
    for (name, value) in exports {
        out.entry(name.as_str()).or_default().push(value);
    }
    out
}

/// The first member read off the root name of the path `e`
/// (`window.location.href` → `location`).
fn first_member(e: &Expr) -> Option<&str> {
    match e.peel_ts() {
        Expr::FieldAccess { obj, field } => match obj.peel_ts() {
            Expr::Var(_) => Some(field.as_str()),
            _ => first_member(obj),
        },
        Expr::IndexAccess { arr, .. } => first_member(arr),
        _ => None,
    }
}

/// Does calling `fn_` write the store?
pub(crate) fn call_writes<'e>(fn_: &'e Expr, bound: Bound<'e, '_>, forms: Forms) -> bool {
    if mover(fn_, bound, 8) {
        return true;
    }
    match fn_.peel_ts() {
        Expr::Var(v) => BARE.contains(&v.as_str()),
        Expr::FieldAccess { obj, field } => {
            (METHODS.contains(&field.as_str())
                && obj.root_var().is_some_and(|r| {
                    ROUTERS.contains(&r.as_str())
                        || (GLOBALS.contains(&r.as_str())
                            && (forms == Forms::Veto
                                || first_member(obj).is_some_and(|m| ROUTERS.contains(&m))))
                }))
                || CLIENT_METHODS.contains(&field.as_str())
                || (FREE_CLIENT_METHODS.contains(&field.as_str())
                    && obj.root_var().is_some_and(|r| bound(r).is_empty()))
        }
        _ => false,
    }
}

/// Does rendering the element `name` write the store?
pub(crate) fn element_writes(name: &str) -> bool {
    ELEMENTS.contains(&name)
}

/// Does the member write `obj.key = …` write the store: is it a write into
/// `location`?
pub(crate) fn member_write_writes(obj: &Expr, key: &MemberKey, forms: Forms) -> bool {
    obj.root_var().is_some_and(|r| {
        r.as_str() == "location"
            || (GLOBALS.contains(&r.as_str())
                && (forms == Forms::Veto
                    || first_member(obj).is_some_and(|m| m == "location")
                    || matches!((obj.peel_ts(), key), (Expr::Var(_), MemberKey::Field(f))
                        if f.as_str() == "location")))
    })
}

/// Is `e` a spelling of a mover, through the bindings? A member of one is
/// too: a method called off a writer writes what it does (SWR's
/// `cache.set`), and so is a member an object literal holds one under (a
/// custom hook's `return { data, mutate }`).
pub(crate) fn mover<'e>(e: &'e Expr, bound: Bound<'e, '_>, depth: usize) -> bool {
    if depth == 0 {
        return false;
    }
    resolved(e, bound).into_iter().any(|t| match t {
        Expr::HookMarker(_, MarkerVal::Summary(sv)) | Expr::SummaryVal(sv) => {
            matches!(sv, SummaryValue::StoreWriter { .. })
        }
        Expr::FieldAccess { obj, field } => member_moves(obj, field, bound, depth - 1),
        Expr::IndexAccess { arr, idx } => matches!(idx.peel_ts(), Expr::Lit(Prim::Int(i))
            if member_moves(arr, &i.to_string(), bound, depth - 1)),
        _ => false,
    })
}

/// Is member `field` of `obj` a mover: a writer member of a shaped hook
/// result, a method of a writer, a writer an object literal holds there
/// after the last entry that may write any member?
fn member_moves<'e>(obj: &'e Expr, field: &str, bound: Bound<'e, '_>, depth: usize) -> bool {
    resolved(obj, bound).into_iter().any(|t| match t {
        Expr::HookMarker(_, MarkerVal::Summary(SummaryValue::Shape { members, .. })) => members
            .iter()
            .any(|(k, v)| k == field && matches!(v, SummaryValue::StoreWriter { .. })),
        Expr::ObjectLit { fields, .. } => members_after_last_spread(fields)
            .iter()
            .rev()
            .find(|(k, _)| k == field)
            .is_some_and(|(_, v)| mover(v, bound, depth)),
        other => mover(other, bound, depth),
    })
}

/// What `e` may be once its names are followed through the bindings, as far
/// as eight names deep: each expression no name stands for, once.
pub(crate) fn resolved<'e>(e: &'e Expr, bound: Bound<'e, '_>) -> Vec<&'e Expr> {
    let mut out: Vec<&'e Expr> = Vec::new();
    let mut seen: Vec<*const Expr> = Vec::new();
    let mut todo = vec![(e, 0usize)];
    while let Some((x, d)) = todo.pop() {
        let x = x.peel_ts();
        if seen.contains(&std::ptr::from_ref(x)) {
            continue;
        }
        seen.push(std::ptr::from_ref(x));
        match x {
            Expr::Var(v) if d < 8 => todo.extend(bound(v).into_iter().map(|r| (r, d + 1))),
            Expr::Var(_) => {}
            _ => out.push(x),
        }
    }
    out
}

/// May one of `args`, a library hook call's arguments from the `from`-th on,
/// carry an option named in `keys` (#296)? A spread anywhere may. Fails
/// closed: a value it cannot read may. A literal, a function, an array
/// literal and an object literal whose own keys name none of them (no
/// spread, no computed key) carry none; a name, what its one binding does;
/// a name no binding of the component gives, nothing only when `function`
/// says it is a function of the program — the fetcher SWR reads a function
/// argument as, never its options.
pub(crate) fn options_may_carry<'e>(
    args: &'e [Expr],
    from: usize,
    keys: &[&str],
    bound: Bound<'e, '_>,
    function: &dyn Fn(&str) -> bool,
) -> bool {
    fn carries<'e>(
        e: &'e Expr,
        keys: &[&str],
        bound: Bound<'e, '_>,
        function: &dyn Fn(&str) -> bool,
        depth: usize,
    ) -> bool {
        if depth == 0 {
            return true;
        }
        match e.peel_ts() {
            Expr::Lit(_) | Expr::FnLit { .. } | Expr::ArrayLit { .. } | Expr::UnaryOp { .. } => {
                false
            }
            Expr::ObjectLit { fields, .. } => fields
                .iter()
                .any(|(k, _)| is_synthetic_key(k) || keys.contains(&k.as_str())),
            Expr::BinOp { lhs, rhs, .. } => {
                carries(lhs, keys, bound, function, depth - 1)
                    || carries(rhs, keys, bound, function, depth - 1)
            }
            Expr::Var(v) => match bound(v).as_slice() {
                [] => !function(v),
                [one] => carries(one, keys, bound, function, depth - 1),
                _ => true,
            },
            _ => true,
        }
    }
    args.iter().any(|a| matches!(a.peel_ts(), Expr::Spread(_)))
        || args
            .iter()
            .skip(from)
            .any(|a| carries(a, keys, bound, function, 8))
}

/// Is the callee `fn_` a member a package's registry entry names, read off
/// the object its hook returned, as the names `bound` holds tell
/// (`router.replace` for `const router = useRouter()` of next, #298)?
pub(crate) fn registry_member<'e>(fn_: &'e Expr, bound: Bound<'e, '_>) -> bool {
    match fn_.peel_ts() {
        Expr::FieldAccess { obj, field } => shape_member(obj, field, bound, 8).is_some(),
        Expr::IndexAccess { arr, idx } => matches!(idx.peel_ts(), Expr::Lit(Prim::Int(i))
            if shape_member(arr, &i.to_string(), bound, 8).is_some()),
        _ => false,
    }
}

/// The summary of member `field` of the shaped hook result `e` names.
fn shape_member<'e>(
    e: &'e Expr,
    field: &str,
    bound: Bound<'e, '_>,
    depth: usize,
) -> Option<&'e SummaryValue> {
    if depth == 0 {
        return None;
    }
    match e.peel_ts() {
        Expr::HookMarker(_, MarkerVal::Summary(SummaryValue::Shape { members, .. })) => {
            members.iter().find(|(k, _)| k == field).map(|(_, v)| v)
        }
        Expr::Var(v) => bound(v)
            .into_iter()
            .find_map(|r| shape_member(r, field, bound, depth - 1)),
        _ => None,
    }
}

/// Where a store writer of the component is handed on as a value — an
/// argument, a prop, a member of a literal handed on, a return — to code
/// whose calls of it the writer walk reads with no binding of this
/// component, so that no row places what it writes (#508's class). A
/// program with one has its store read as moving after any write (#296,
/// `churn`). `None`: none; else the statement it is in, when it has a
/// position. A writer called where it is bound, or through a literal a name
/// binds (`r.mutate()`), is walked here; a closure calling one that another
/// component runs is the walk's (`setters`, a call through a name of its
/// builder).
pub(crate) fn escape<'e>(
    render: &'e CFG,
    hooks: &'e [crate::ir::hooks::HookEntry],
    exports: &'e HashMap<Var, Expr>,
) -> Option<Option<crate::ir::source_range::SourceRange>> {
    let outer = bindings(render, exports);
    std::iter::once(render)
        .chain(hooks.iter().filter_map(|h| h.body_cfg()))
        .find_map(|body| {
            Escapes {
                outer: &outer,
                element: std::cell::Cell::new(None),
            }
            .body(body, &[])
        })
}

/// Where an expression sits, for [`escape`].
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pos {
    /// Read, called, or bound: a writer there is one the walk resolves.
    Read,
    /// Handed on as a value.
    Value,
}

struct Escapes<'e, 'o> {
    outer: &'o HashMap<&'e str, Vec<&'e Expr>>,
    /// The element a writer escapes into, when that is how it escapes: a
    /// position for a statement that has none (the render's return).
    element: std::cell::Cell<Option<crate::ir::source_range::SourceRange>>,
}

impl<'e> Escapes<'e, '_> {
    /// The first statement of `body` (nested in the bodies `inner` binds
    /// names of) a writer escapes at.
    fn body(
        &self,
        body: &'e CFG,
        inner: &[&HashMap<&'e str, Vec<&'e Expr>>],
    ) -> Option<Option<crate::ir::source_range::SourceRange>> {
        let local = local_bindings(body);
        let mut scopes: Vec<&HashMap<&'e str, Vec<&'e Expr>>> = inner.to_vec();
        scopes.push(&local);
        for block in body.blocks.values() {
            for stmt in &block.stmts {
                let found = match stmt {
                    Stmt::Let { rhs, .. } | Stmt::Assign { rhs, .. } => {
                        self.expr(rhs, Pos::Read, &scopes)
                    }
                    Stmt::MemberWrite { obj, rhs, .. } => {
                        self.expr(obj, Pos::Read, &scopes) || self.expr(rhs, Pos::Value, &scopes)
                    }
                    Stmt::ExprStmt(e, _) => self.expr(e, Pos::Read, &scopes),
                };
                if found {
                    return Some(stmt.span().or(self.element.get()));
                }
            }
            if let crate::ir::cfg::Terminator::Return(e, _) = &block.term
                && self.expr(e, Pos::Value, &scopes)
            {
                return Some(self.element.get());
            }
        }
        None
    }

    fn bound(&self, scopes: &[&HashMap<&'e str, Vec<&'e Expr>>], v: &str) -> Vec<&'e Expr> {
        scopes
            .iter()
            .rev()
            .find_map(|s| s.get(v))
            .or_else(|| self.outer.get(v))
            .cloned()
            .unwrap_or_default()
    }

    fn expr(&self, e: &'e Expr, pos: Pos, scopes: &[&HashMap<&'e str, Vec<&'e Expr>>]) -> bool {
        if pos == Pos::Value && self.holds_writer(e, scopes, 8) {
            return true;
        }
        match e {
            Expr::Call { fn_, args, .. } | Expr::New { fn_, args, .. } => {
                let callee = match fn_.peel_ts() {
                    Expr::FieldAccess { obj, .. } => self.expr(obj, Pos::Read, scopes),
                    other => self.expr(other, Pos::Read, scopes),
                };
                callee || args.iter().any(|a| self.expr(a, Pos::Value, scopes))
            }
            Expr::ObjectLit { fields, .. } => fields.iter().any(|(_, v)| self.expr(v, pos, scopes)),
            Expr::ArrayLit { elems, .. } => elems.iter().any(|x| self.expr(x, pos, scopes)),
            Expr::CompApp { props, span, .. } => {
                let found = self.expr(props, Pos::Value, scopes);
                if found && self.element.get().is_none() {
                    self.element.set(*span);
                }
                found
            }
            Expr::NativeElem {
                props, children, ..
            } => {
                self.expr(props, Pos::Read, scopes)
                    || children.iter().any(|c| self.expr(c, Pos::Read, scopes))
            }
            Expr::FnLit { body_cfg, .. } => self.body(body_cfg, scopes).is_some(),
            Expr::BinOp { lhs, rhs, .. } => {
                self.expr(lhs, Pos::Value, scopes) || self.expr(rhs, Pos::Value, scopes)
            }
            Expr::Spread(inner) => self.expr(inner, Pos::Value, scopes),
            Expr::TSAnnotated(inner) => self.expr(inner, pos, scopes),
            _ => {
                let mut found = false;
                e.for_each_child(&mut |c| found |= self.expr(c, Pos::Read, scopes));
                found
            }
        }
    }

    /// Is `e` a writer, or a literal holding one, through the bindings? As
    /// far as [`mover`] reads a writer: through as many names.
    fn holds_writer(
        &self,
        e: &'e Expr,
        scopes: &[&HashMap<&'e str, Vec<&'e Expr>>],
        depth: usize,
    ) -> bool {
        if depth == 0 {
            return false;
        }
        let bound = |v: &str| self.bound(scopes, v);
        mover(e, &bound, 8)
            || resolved(e, &bound).into_iter().any(|t| match t {
                Expr::ObjectLit { fields, .. } => fields
                    .iter()
                    .any(|(_, v)| self.holds_writer(v, scopes, depth - 1)),
                Expr::ArrayLit { elems, .. } => elems
                    .iter()
                    .any(|x| self.holds_writer(x, scopes, depth - 1)),
                _ => false,
            })
    }
}

/// Does `body` write the store anywhere — nested closures included, whether
/// or not anything calls them: a redirect sits in a continuation as often as
/// in the body? A name resolves in the closure that binds it, else in
/// `render`, where a mover is bound and called from a body. This is the
/// program-wide reading the convergence proof takes (`churn::build_edges`),
/// beside the rows the writer walk places.
pub(crate) fn body_writes<'e>(body: &'e CFG, render: &HashMap<&'e str, Vec<&'e Expr>>) -> bool {
    let local = local_bindings(body);
    let bound = |v: &str| -> Vec<&'e Expr> {
        local
            .get(v)
            .or_else(|| render.get(v))
            .cloned()
            .unwrap_or_default()
    };
    fn expr<'e>(
        e: &'e Expr,
        bound: Bound<'e, '_>,
        render: &HashMap<&'e str, Vec<&'e Expr>>,
    ) -> bool {
        match e {
            Expr::Call { fn_, .. } | Expr::New { fn_, .. }
                if call_writes(fn_, bound, Forms::Veto) =>
            {
                return true;
            }
            Expr::CompApp { name, .. } if element_writes(name) => return true,
            Expr::FnLit { body_cfg, .. } => return body_writes(body_cfg, render),
            _ => {}
        }
        let mut found = false;
        e.for_each_child(&mut |c| found |= expr(c, bound, render));
        found
    }
    let mut found = false;
    body.for_each_expr(&mut |e| found |= expr(e, &bound, render));
    found
        || body.blocks.values().any(|b| {
            b.stmts.iter().any(|s| {
                matches!(s, Stmt::MemberWrite { obj, key, .. }
                    if member_write_writes(obj, key, Forms::Veto))
            })
        })
}
