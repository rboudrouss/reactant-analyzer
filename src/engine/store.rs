//! The store (#298, ADR-046): every library store and the URL together are
//! one program-wide pseudo-slot, [`STORE_SLOT`], owned by
//! [`ComponentId::STORE`] — a slot no component of the program owns. A
//! [`SummaryValue::Held`] hook result, or such a member of a shaped one,
//! reads it (`render_deps::Source::Store`, a versioned trigger row); a call
//! that writes it is a may-write row of the slot-writer relation with
//! `owner: Some(ComponentId::STORE)` (`setters::collect_slot_writers`), a
//! foreign write the graph never kills.
//!
//! A store writer is first a value: a [`SummaryValue::StoreWriter`] is a
//! setter of `STORE_SLOT` in the domain, which the heap carries wherever it
//! goes, so a call of it is the store's write where the call runs, as a
//! state setter's is (#508); the writer walk turns a site on that slot into
//! the store's row. The forms decided here are the spellings no summary
//! names, and what the convergence proof's veto reads: a writer read off a
//! shaped hook result or a method off one, through the bindings and the
//! object literals they hold; a bare `navigate` / `redirect`; a router,
//! history, navigation or location method that changes the URL, under
//! `window` or `document` too; a TanStack Query client's writing method
//! under its name; a write of a `location` member; a `<Navigate/>` /
//! `<Redirect/>` element. A call the analysis cannot see into is assumed not
//! to write the store, the assumption the convergence proof already made of
//! it (#161, `docs/limitations.md`).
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
    expr::{
        Expr, MarkerVal, Prim, SPREAD_KEY_PREFIX, SummaryValue, is_synthetic_key,
        members_after_last_spread,
    },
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
/// spread, no computed key) carry none; a name, what any binding of it does;
/// a name no binding of the component gives, nothing only when it is a
/// function of the program — the fetcher SWR reads a function argument as,
/// never its options; a spread, a member of a literal and a call the reader
/// follows ([`carries`]), what they hold.
pub(crate) fn options_may_carry<'e>(
    args: &'e [Expr],
    from: usize,
    keys: &[&str],
    bound: Bound<'e, '_>,
    names: &dyn OptionNames,
) -> bool {
    args.iter().any(|a| matches!(a.peel_ts(), Expr::Spread(_)))
        || args
            .iter()
            .skip(from)
            .any(|a| carries(a, keys, bound, names, 8))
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
        bound: Bound<'x, '_>,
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
    bound: Bound<'x, '_>,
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
                carries(v, keys, bound, names, depth - 1)
            } else {
                is_synthetic_key(k) || keys.contains(&k.as_str())
            }
        }),
        Expr::BinOp { lhs, rhs, .. } => {
            carries(lhs, keys, bound, names, depth - 1)
                || carries(rhs, keys, bound, names, depth - 1)
        }
        Expr::Var(v) => match bound(v).as_slice() {
            [] => !names.function(v),
            some => some
                .iter()
                .any(|r| carries(r, keys, bound, names, depth - 1)),
        },
        Expr::Call { fn_, args, .. } => match fn_.peel_ts() {
            Expr::Var(v) if bound(v).is_empty() => {
                names.call(v, args, keys, bound, depth - 1).unwrap_or(true)
            }
            _ => true,
        },
        Expr::FieldAccess { obj, field } => {
            member_carries(obj, field, keys, bound, names, depth - 1)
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
    bound: Bound<'x, '_>,
    names: &dyn OptionNames,
    depth: usize,
) -> bool {
    if depth == 0 {
        return true;
    }
    match obj.peel_ts() {
        Expr::Var(v) => match bound(v).as_slice() {
            [] => true,
            some => some
                .iter()
                .any(|r| member_carries(r, field, keys, bound, names, depth - 1)),
        },
        Expr::ObjectLit { fields, .. } => fields.iter().any(|(k, v)| {
            if k == field {
                carries(v, keys, bound, names, depth - 1)
            } else {
                is_synthetic_key(k)
            }
        }),
        Expr::Lit(_) => false,
        _ => true,
    }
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
