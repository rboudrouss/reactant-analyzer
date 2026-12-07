use std::collections::BTreeSet;

use std::collections::{HashMap, HashSet};

use crate::{
    domains::{
        AbstractDomain, AnalysisCtx, Transfer,
        impls::{BoolVal, Interval, SetterVal, Stability, StateValue, StrConst},
        interp::{
            access_key, alloc_literal, call_targets, callback_sites, closure_env, escape_at,
            exec_stmt_with_callbacks, receiver_kind, returned_sites, run_cfg,
        },
        stores::{AbstractEnv, EnvVal, Heap, HeapValue, Sites, member_key},
    },
    engine::{
        component_cache::{CacheKey, CacheProps},
        component_registry::ChildLookup,
        purity::Kind,
    },
    ir::{
        ComponentId,
        bindings::binding_of,
        cfg::CFG,
        expr::{BinOp, ElementLeaf, ElementOrigin, Expr, MarkerVal, Prim, SummaryValue, UnaryOp},
        hooks::{Arity, DepsArg, HookEntry},
        stmt::Stmt,
        types::{ExprId, Symbol},
    },
};

// ── StateValueTransfer ────────────────────────────────────────────────────────

pub struct StateValueTransfer;

impl Transfer for StateValueTransfer {
    type Domain = StateValue;

    fn eval_expr(
        &self,
        expr: &Expr,
        env: &AbstractEnv<StateValue>,
        ctx: &mut AnalysisCtx<StateValue>,
    ) -> StateValue {
        eval_state_value(expr, env, ctx)
    }

    fn exec_stmt(
        &self,
        stmt: &Stmt,
        env: &mut AbstractEnv<StateValue>,
        ctx: &mut AnalysisCtx<StateValue>,
    ) {
        exec_stmt_with_callbacks(self, stmt, env, ctx);
    }

    /// A memo holds what some recompute handed back, so its kinds are those of
    /// one recompute, and its reference changes only when the deps let it
    /// recompute: the deps' **may** bound. Recomputing is not changing
    /// (`useMemo(() => 0, [{}])` is `0` at every render, #199), so the memo is
    /// a new reference every render only when it surely recomputes (a dep is
    /// a new reference every render) and each recompute surely allocates. A
    /// value whose kinds were `reference` alone made `useMemo(() => 0, [])`
    /// an object, which a truthiness guard then killed (#198).
    fn recompute_memo(
        &self,
        component: ComponentId,
        memo: &HookEntry,
        render_cfg: &CFG,
        env: &AbstractEnv<StateValue>,
        ctx: &mut AnalysisCtx<StateValue>,
    ) -> EnvVal<StateValue> {
        // One recompute: a memo's body, run against the real stores (ADR-020
        // item 8), with the sites it returns; for a callback, the function it
        // hands back (#320) — a literal's closure, allocated at the hook's
        // site with what it captures here, as an inline arrow is, or the
        // argument itself. Every reader of a closure (a call through a name,
        // a prop, an escape) then finds the callback where it finds an arrow.
        // A body no run returns from bounds nothing.
        let (deps, value, sites) = match memo {
            HookEntry::Memo { body_cfg, deps, .. } => {
                let run = run_cfg(self, body_cfg, env.clone(), ctx, 0);
                let sites = returned_sites(self, body_cfg, &run.exits, ctx);
                (deps, run.ret, sites)
            }
            HookEntry::Callback {
                literal: true,
                deps,
                ..
            } => {
                let sites = callback_sites(self, memo, env, ctx);
                (deps, StateValue::reference(Stability::PerRender), sites)
            }
            HookEntry::Callback { deps, .. } => match memo.callback_argument() {
                Some(arg) => {
                    let sites = callback_sites(self, memo, env, ctx);
                    (deps, eval_state_value(arg, env, ctx), sites)
                }
                None => (deps, StateValue::top(), None),
            },
            _ => return EnvVal::Val(StateValue::top()),
        };
        let value = memo_value(component, deps, value, render_cfg, env, ctx);
        EnvVal::located(sites, value)
    }
}

/// What a recompute's `value` is as the memo's value: its kinds, with a
/// reference that changes only when `deps` let the memo recompute.
fn memo_value(
    component: ComponentId,
    deps: &DepsArg,
    value: StateValue,
    render_cfg: &CFG,
    env: &AbstractEnv<StateValue>,
    ctx: &mut AnalysisCtx<StateValue>,
) -> StateValue {
    let value = if value.is_bottom_value() {
        StateValue::top()
    } else {
        value
    };
    // No deps argument: React recomputes at every render, so the memo is
    // what its body is at that render.
    if matches!(deps, DepsArg::Absent) {
        return value;
    }
    let (may, fresh_dep) = deps_change(component, deps, render_cfg, env, ctx);
    if fresh_dep && value.is_unstable_reference_only() {
        return value;
    }
    if value.reference.is_bottom() {
        return value;
    }
    // Recomputed at a render nothing moved, the memo is new there only if
    // its body may allocate; otherwise it is what its body reads (#304).
    let may_allocate = matches!(
        value.reference,
        Stability::PerRender | Stability::MayBeFresh
    );
    StateValue {
        reference: match may {
            Stability::MayBeFresh if !may_allocate => Stability::Unknown,
            may => may,
        },
        ..value
    }
}

/// The renders at which a deps list may let its hook recompute (a may bound),
/// and whether some dep is surely a new reference at every render, so the
/// hook surely recomputes at every render.
///
/// No readable list bounds nothing: `Stable` would be a *must* claim about a
/// list the IR never saw, which is how `useMemo(fn, deps)` used to read as
/// pinned forever; `[]` pins the hook, but only an array *known* to be empty.
/// Such a list may hold a new reference at every render: `MayBeFresh`.
fn deps_change(
    component: ComponentId,
    deps: &DepsArg,
    render_cfg: &CFG,
    env: &AbstractEnv<StateValue>,
    ctx: &mut AnalysisCtx<StateValue>,
) -> (Stability, bool) {
    let Some(list) = deps.list() else {
        return (Stability::MayBeFresh, false);
    };
    if list.arity == Arity::Exact(0) {
        return (Stability::Stable, false);
    }
    if list.is_empty() {
        // Every entry is a spread whose source the fold cannot reach.
        return (Stability::MayBeFresh, false);
    }
    let mut may = Stability::Bottom;
    let mut fresh = false;
    for (i, dep) in list.as_slice().iter().enumerate() {
        // Structural projection (ADR-017): a dep that IS a state slot moves
        // only at the slot's setter events, whatever the slot's kind; its
        // value cannot say so, version labels living on the reference slot.
        if let Expr::StateVal(l) = dep.peel_ts() {
            may = may.join(&Stability::versioned_by(component, *l));
            continue;
        }
        let val = eval_state_value(dep, env, ctx);
        // A spread's source is not compared, its elements are: they hold
        // only while the source is a reference that moves at slot events.
        if list.spread_at.contains(&i) {
            let held = val.is_reference_only()
                && matches!(val.reference, Stability::Stable | Stability::Versioned(_));
            may = may.join(&if held {
                val.reference.clone()
            } else {
                Stability::Unknown.join(&val.reference)
            });
            continue;
        }
        // A name is read at the render's exit, so its value there is its
        // value at the call only when it is bound once.
        let bound_once = match dep.peel_ts() {
            Expr::Var(v) => binding_of(v, render_cfg).is_some(),
            _ => true,
        };
        fresh |= bound_once && val.is_unstable_reference_only();
        // A dep whose reference is versioned keeps its labels (`to_stability`
        // would erase them if another slot is ⊤); a dep in motion may move at
        // any render, which is the may side of `PerRender`: a number with
        // what it is computed from, a reference that may be new with nothing
        // moving (#304).
        may = may.join(&match val.versioned_reference() {
            Some(v) => v,
            None => match val.to_stability() {
                Stability::PerRender => Stability::Unknown.join(&val.reference),
                s => s,
            },
        });
    }
    (may, fresh)
}

// ── Expression evaluator ──────────────────────────────────────────────────────

fn eval_state_value(
    expr: &Expr,
    env: &AbstractEnv<StateValue>,
    ctx: &mut AnalysisCtx<StateValue>,
) -> StateValue {
    match expr {
        Expr::Lit(Prim::Int(n)) => StateValue::number(Interval::point(*n as f64)),
        Expr::Lit(Prim::Float(f)) => StateValue::number(Interval::point(*f)),
        Expr::Lit(Prim::Bool(b)) => {
            StateValue::boolean(if *b { BoolVal::True } else { BoolVal::False })
        }
        Expr::Lit(Prim::String(s)) => StateValue::str_singleton(s.to_string()),
        Expr::Lit(Prim::Null) => StateValue::null(),
        Expr::Lit(Prim::Unit) => StateValue::undefined(),

        Expr::Var(v) => env.lookup(v),
        Expr::StateVal(label) => {
            let mut val = ctx.state.get(*label);
            // ADR-017 read-side conversion: the store holds the join of
            // *written* values (event view); what a render *reads* can only
            // change at setter events of this slot (cross-render view). The
            // written value's allocation freshness (`PerRender`) must not
            // leak into reads. Assumes sets happen outside render — the
            // violation has its own diagnostic (`setter-in-render`).
            if val.reference != Stability::Bottom {
                val.reference = Stability::versioned_by(ctx.component, *label);
            }
            val
        }
        Expr::StateSetter(label) => StateValue::component_setter(ctx.component, *label),
        Expr::MemoVal(label) | Expr::CallbackVal(label) => ctx.memo.get(*label),
        // Call-site marker. A React hook with no tracked result really does
        // return `undefined`; an unresolved custom hook returns ⊤. Reading the
        // latter as `undefined` made it *provably stable* (`to_stability`
        // joins `Stable` for `undef`) and silenced every stability-gated rule
        // on it — a false negative.
        Expr::HookMarker(_, MarkerVal::Undefined) => StateValue::undefined(),
        Expr::HookMarker(label, MarkerVal::Unknown) => match ctx.query.context_read(*label) {
            Some(cell) => cell.val.as_val(),
            None => StateValue::top(),
        },
        // `useRef` hands back the same container every render — a reference,
        // and a stable one. Both halves matter: `undefined` was stable too, but
        // it was not a reference, so the identity was invisible.
        Expr::HookMarker(_, MarkerVal::StableRef) => StateValue::reference(Stability::Stable),
        // A summarized library hook reads exactly as its summary; the marker
        // is kept (rather than replaced by a bare `SummaryVal`) so the label
        // stays anchored at the call site.
        Expr::HookMarker(_, MarkerVal::Summary(sv)) => summary_value(sv),

        Expr::ObjectLit { .. } => StateValue::reference(Stability::PerRender),
        Expr::ArrayLit { .. } => StateValue::reference(Stability::PerRender),
        // A new array at every call of the body (#324).
        Expr::Arguments { .. } => StateValue::reference(Stability::PerRender),
        Expr::FnLit { .. } => StateValue::reference(Stability::PerRender),
        // An element is an object `createElement` allocates at every render
        // (#200); a component's is evaluated for what its child does.
        Expr::NativeElem { .. } => StateValue::reference(Stability::PerRender),

        Expr::CompApp {
            name,
            props,
            origin,
            span,
            value,
        } => {
            eval_element(
                name,
                props,
                origin.as_deref(),
                value.as_deref(),
                *span,
                env,
                ctx,
            );
            StateValue::reference(Stability::PerRender)
        }

        Expr::BinOp { op, lhs, rhs } => {
            let l = eval_state_value(lhs, env, ctx);
            let r = eval_state_value(rhs, env, ctx);
            eval_binop(op, l, r)
        }

        Expr::UnaryOp { op, arg } => {
            let v = eval_state_value(arg, env, ctx);
            eval_unary(op, v)
        }

        // Code the analysis does not see, handed `args` (the lowering's
        // `handed_out`): what an `await` or a `for await` element settles to,
        // which code that runs when it settles produces. Anything, a new
        // object included (#304): never a must-fresh reference.
        Expr::Call { fn_, .. } if matches!(fn_.as_ref(), Expr::SummaryVal(SummaryValue::Top)) => {
            StateValue::top().join(&StateValue::reference(Stability::PerRender))
        }
        // A call the pass ran is what its bodies returned (#333).
        Expr::Call { id, fn_, args } => match ctx.returns.get(*id) {
            Some(returned) => returned.as_val(),
            None => builtin_result(fn_, env, ctx)
                .or_else(|| allocating_call(fn_, args, env, ctx))
                .unwrap_or_else(StateValue::top),
        },
        // `new` of a program class is what its construction body returned
        // (#335): the instance, or the object its constructor returns. Any
        // other `new` allocates: a fresh reference, whose members stay ⊤
        // (#158).
        Expr::New { id, .. } => match ctx.returns.get(*id) {
            Some(returned) => returned.as_val(),
            None => StateValue::reference(Stability::PerRender),
        },

        Expr::FieldAccess { obj, field } => eval_field_access(obj, field, env, ctx),
        Expr::IndexAccess { arr, idx } => eval_index_access(arr, idx, env, ctx),

        Expr::TSAnnotated(inner) => eval_state_value(inner, env, ctx),

        Expr::SummaryVal(sv) => summary_value(sv),

        // A spread argument stands for entries of its operand at positions
        // nobody knows: any value.
        Expr::Spread(inner) => {
            eval_state_value(inner, env, ctx);
            StateValue::top()
        }
    }
}

/// The abstract value a [`SummaryValue`] denotes. One table, so the marker and
/// the standalone `SummaryVal` can never disagree about what a summary means.
fn summary_value(sv: &crate::ir::expr::SummaryValue) -> StateValue {
    match sv {
        crate::ir::expr::SummaryValue::Top => StateValue::top(),
        crate::ir::expr::SummaryValue::StableRef => StateValue::reference(Stability::Stable),
        crate::ir::expr::SummaryValue::UnstableRef => StateValue::reference(Stability::PerRender),
        // Value-wise a wrapper is just a function, stable or not; what makes it
        // a wrapper is when it runs its argument, which no value can say.
        crate::ir::expr::SummaryValue::Wrapper { stable } => StateValue::reference(if *stable {
            Stability::Stable
        } else {
            Stability::PerRender
        }),
        // The container carries no claim — the members do, and they are read
        // off the heap by `eval_field_access`. Answering anything narrower
        // here would credit the object itself with a stability the library
        // only promises per member.
        crate::ir::expr::SummaryValue::Shape { .. } => StateValue::top(),
        crate::ir::expr::SummaryValue::Held => StateValue::top(),
        // What a store writer does when called is the store's business;
        // value-wise it is a function, stable or not.
        crate::ir::expr::SummaryValue::StoreWriter { stable } => {
            if *stable {
                StateValue::reference(Stability::Stable)
            } else {
                StateValue::top()
            }
        }
        crate::ir::expr::SummaryValue::Str => StateValue::str_top(),
    }
}

/// The methods of a primitive's prototype whose result is a string or a
/// boolean whatever their arguments (ECMA-262 §22.1.3 `String.prototype`,
/// §21.1.3 `Number.prototype`, §20.3.3 `Boolean.prototype`): `(typeof of the
/// receiver, method, result)`. Each returns its kind or throws; none is
/// shared by another kind of primitive under a different result.
const PRIMITIVE_METHODS: &[(&str, &str, &str)] = &[
    ("string", "charAt", "string"),
    ("string", "concat", "string"),
    ("string", "normalize", "string"),
    ("string", "padEnd", "string"),
    ("string", "padStart", "string"),
    ("string", "repeat", "string"),
    ("string", "replace", "string"),
    ("string", "replaceAll", "string"),
    ("string", "slice", "string"),
    ("string", "substr", "string"),
    ("string", "substring", "string"),
    ("string", "toLocaleLowerCase", "string"),
    ("string", "toLocaleUpperCase", "string"),
    ("string", "toLowerCase", "string"),
    ("string", "toString", "string"),
    ("string", "toUpperCase", "string"),
    ("string", "toWellFormed", "string"),
    ("string", "trim", "string"),
    ("string", "trimEnd", "string"),
    ("string", "trimLeft", "string"),
    ("string", "trimRight", "string"),
    ("string", "trimStart", "string"),
    ("string", "valueOf", "string"),
    ("string", "endsWith", "boolean"),
    ("string", "includes", "boolean"),
    ("string", "isWellFormed", "boolean"),
    ("string", "startsWith", "boolean"),
    ("number", "toExponential", "string"),
    ("number", "toFixed", "string"),
    ("number", "toLocaleString", "string"),
    ("number", "toPrecision", "string"),
    ("number", "toString", "string"),
    ("boolean", "toString", "string"),
    ("boolean", "valueOf", "boolean"),
];

/// What a call of a builtin of the realm returns, by the language's
/// semantics (#475), when the callee is surely that builtin; `None` for any
/// other callee:
///
/// - a method of [`PRIMITIVE_METHODS`] off a receiver every kind of which is
///   a primitive whose prototype is the language's, or `null` or
///   `undefined`, off which the call throws ([`StateValue::primitive_kinds`]):
///   the join of what each kind's method returns, a kind lacking it throwing;
/// - `String(x)`, a string (§22.1.1.1: `""`, a symbol's description, or
///   `ToString(x)`); `Boolean(x)`, a boolean (§20.3.1.1: `ToBoolean`);
/// - `JSON.stringify(x)`, a string or `undefined` (§25.5.2: `undefined`
///   for a function, a symbol, `undefined`).
///
/// A global is the language's where nothing the call sees binds its name and
/// no file binds it or writes into it ([`crate::engine::ModuleScope::builtin_global`]).
fn builtin_result(
    callee: &Expr,
    env: &AbstractEnv<StateValue>,
    ctx: &mut AnalysisCtx<StateValue>,
) -> Option<StateValue> {
    let language = |g: &str, env: &AbstractEnv<StateValue>, ctx: &AnalysisCtx<StateValue>| {
        env.lookup_env_val(g).is_none() && ctx.query.builtin_global(g)
    };
    let of_kind = |kind: &str| match kind {
        "string" => StateValue::str_top(),
        _ => StateValue::boolean(BoolVal::Top),
    };
    match callee.peel_ts() {
        Expr::Var(g) if g == "String" && language(g, env, ctx) => Some(of_kind("string")),
        Expr::Var(g) if g == "Boolean" && language(g, env, ctx) => Some(of_kind("boolean")),
        Expr::FieldAccess { obj, field }
            if field == "stringify"
                && matches!(obj.peel_ts(), Expr::Var(j) if j == "JSON" && language(j, env, ctx)) =>
        {
            Some(StateValue::str_top().join(&StateValue::undefined()))
        }
        Expr::FieldAccess { obj, field }
            if PRIMITIVE_METHODS.iter().any(|(_, m, _)| m == field) =>
        {
            let kinds = eval_state_value(obj, env, ctx).primitive_kinds()?;
            let proto = |t: &str| match t {
                "string" => "String",
                "number" => "Number",
                _ => "Boolean",
            };
            if !language("Object", env, ctx) || kinds.iter().any(|t| !language(proto(t), env, ctx))
            {
                return None;
            }
            kinds
                .iter()
                .filter_map(|t| {
                    PRIMITIVE_METHODS
                        .iter()
                        .find(|(on, m, _)| on == t && m == field)
                        .map(|(_, _, gives)| of_kind(gives))
                })
                .reduce(|a, b| a.join(&b))
        }
        _ => None,
    }
}

/// What a call of a builtin that allocates hands back, `None` for any other
/// callee. A *freshly allocated reference* on every call — never the
/// receiver, never a cached object — is `reference(PerRender)` instead of ⊤
/// (same seeding as `ArrayLit`), which lets `always-unstable-deps` *prove*
/// that `const items = arr.map(f)` in a deps array defeats memoization.
///
/// Four cases keep the proof honest:
/// - **the receiver of an array method** (`map`, `filter`, `slice`, …) is
///   an array only where [`receiver_kind`] knows it (#312): any other object
///   may have a method of that name, which may return anything, the
///   receiver included (`None.map(f)` returns `None`). Off a receiver of
///   unknown kind the result is a new reference on some path and anything on
///   the others, so it may be new at a render nothing moved (`MayBeFresh`).
/// - **kind-ambiguous methods** (`slice`, `concat`): on a string receiver
///   they return a *primitive*, which `Object.is` value-compares — claiming
///   a per-render reference for `id.slice(0, 8)` would be a false proof, so
///   the result is ⊤ (#22).
/// - **in-place methods** (`sort`, `reverse`, `fill`, `copyWithin`,
///   `Object.assign`): they return the receiver itself — same identity, the
///   opposite fact.
/// - **builtins that allocate only where the result is an object** (#306):
///   `JSON.parse` returns whatever the text encodes (`JSON.parse("1")` is
///   `1`), and anything a reviver returns; `structuredClone(x)` copies a
///   primitive `x` as itself. Each is a new reference where it is one, and
///   may be a primitive elsewhere: never a must-fresh reference alone.
fn allocating_call(
    callee: &Expr,
    args: &[Expr],
    env: &AbstractEnv<StateValue>,
    ctx: &mut AnalysisCtx<StateValue>,
) -> Option<StateValue> {
    let callee = callee.peel_ts();
    let fresh = StateValue::reference(Stability::PerRender);
    let gives = returns_no_input(callee, &mut |obj| {
        receiver_kind(&StateValueTransfer, obj, env, ctx)
    });
    let Some(gives) = gives else {
        return array_method(callee).then(|| StateValue::top().join(&fresh));
    };
    let allocates = match callee {
        // A deep copy of an object, the value itself of a primitive; a
        // function cannot be cloned (it throws).
        Expr::Var(v) if v == "structuredClone" => {
            let x = match args.first() {
                Some(arg) => eval_state_value(arg, env, ctx),
                None => StateValue::top(),
            };
            let object = x.reference != Stability::Bottom || x.setter != SetterVal::Bottom;
            return Some(StateValue {
                reference: if object {
                    Stability::PerRender
                } else {
                    Stability::Bottom
                },
                setter: SetterVal::Bottom,
                ..x
            });
        }
        // Any JSON value, a new object or array where it is one; with a
        // reviver, anything the reviver returns.
        Expr::FieldAccess { field, .. } if field == "parse" => {
            return Some(match args.len() {
                0 | 1 => StateValue::json_value(),
                _ => StateValue::top().join(&fresh),
            });
        }
        // A string's `slice` or `concat` is a primitive (#22).
        _ => gives != Kind::Str,
    };
    allocates.then_some(fresh)
}

/// Is `callee` a method an array (a string, for `split`) has that returns a
/// new array, by its name alone?
fn array_method(callee: &Expr) -> bool {
    match callee.peel_ts() {
        Expr::FieldAccess { field, .. } => matches!(
            field.as_str(),
            "map"
                | "filter"
                | "flat"
                | "flatMap"
                | "toSorted"
                | "toReversed"
                | "toSpliced"
                | "with"
                | "split"
                | "slice"
                | "concat"
        ),
        _ => false,
    }
}

/// The callees [`allocating_call`] reads, the one list of them: each returns
/// a new array or object, or a primitive, never one of its inputs — what a
/// proof that a value is not an input's needs of a call (#309). An array
/// method is the builtin only off a receiver `receiver` gives the kind of
/// (a string for `split`, an array or a string for `slice` and `concat`):
/// off any other it may be a method of the program's or of a library's,
/// which may return its receiver (#312). The kind of the result —
/// `Kind::Unknown` for an object or a value of several kinds — or `None`
/// for any other call.
pub(crate) fn returns_no_input(
    callee: &Expr,
    receiver: &mut dyn FnMut(&Expr) -> Kind,
) -> Option<Kind> {
    let global = |obj: &Expr, name: &str| matches!(obj, Expr::Var(v) if v == name);
    match callee.peel_ts() {
        Expr::Var(v) if v == "structuredClone" => Some(Kind::Unknown),
        Expr::FieldAccess { obj, field } => match field.as_str() {
            "map" | "filter" | "flat" | "flatMap" | "toSorted" | "toReversed" | "toSpliced"
            | "with" => (receiver(obj) == Kind::Array).then_some(Kind::Array),
            "split" => (receiver(obj) == Kind::Str).then_some(Kind::Array),
            "slice" | "concat" => match receiver(obj) {
                kind @ (Kind::Array | Kind::Str) => Some(kind),
                _ => None,
            },
            "from" | "of" if global(obj, "Array") => Some(Kind::Array),
            "keys" | "values" | "entries" if global(obj, "Object") => Some(Kind::Array),
            "fromEntries" if global(obj, "Object") => Some(Kind::Unknown),
            "parse" if global(obj, "JSON") => Some(Kind::Unknown),
            _ => None,
        },
        _ => None,
    }
}

/// Hand `props_expr` to a child the analysis cannot resolve, code it does
/// not see. Every prop escapes (#289): each closure it reaches runs with the
/// handlers once per round, from the render's exit env with every parameter
/// ⊤ ([`run_escaped`](crate::domains::interp::run_escaped)), so a write its
/// body makes through a name it binds, a destructuring or a nested call
/// lands as any body's does. And every slot whose setter the escape walk
/// finds in a prop is joined with ⊤, as before, through
/// [`AnalysisCtx::write_slot`] — an own slot in `ctx.state`, a forwarded
/// ancestor's in the `SharedStateStore` its fixpoint imports: the fallback
/// wherever the run falls short, so no slot is written less than it was.
///
/// The relation records each prop at the element (ADR-047: the props object,
/// the prop's index) and, when the child is `unseen` — the program does not
/// analyse it, rather than this pass alone — marks the element so: that code
/// may call what a prop reaches at any time, a render included, so the writer
/// walk reads the position as an unseen callee's argument, never as an event
/// handler (#325). `package`: the element's name is imported from a
/// specifier the resolver maps to no file (#389), so the child is a
/// package's code, not the program's ([`crate::engine::Handover`]). That is
/// where the run's assumption that a package component calls its function
/// props only from an event handler is read, once
/// ([`crate::assumptions::Assumption::PackagePropsRunOnEvents`]): the state
/// still takes every write such a prop may make, and the writer walk times
/// it as an event's.
fn havoc_setter_props(
    props_expr: &Expr,
    unseen: bool,
    package: bool,
    env: &AbstractEnv<StateValue>,
    ctx: &mut AnalysisCtx<StateValue>,
) {
    let Expr::ObjectLit { id, fields } = props_expr else {
        return;
    };
    if unseen {
        let child = crate::engine::calls::UnseenChild::of(
            package,
            ctx.query.package_props_run_on_events(),
            ctx.query.package_props_run_on_user_events(),
        );
        ctx.record(|r| r.mark_unseen_element(*id, child));
    }
    let mut setters: Vec<(ComponentId, crate::ir::types::HookLabel)> = Vec::new();
    for (i, (_, v)) in fields.iter().enumerate() {
        escape_at(&StateValueTransfer, v, env, ctx, Some((*id, i)));
        // Bare setter prop (`<X onOpenChange={setOpen}/>`): the value
        // carries its owner (`StateSetter` always evals to a
        // `component_setter`, intra included).
        setters.extend(eval_state_value(v, env, ctx).setters());
        // Everything a function value can smuggle a setter through: spread
        // objects, closures wrapping a setter call, heap-allocated FnLits.
        collect_escaping_setters(v, env, ctx, &mut setters, &mut HashSet::new());
    }
    for (comp, label) in setters {
        ctx.write_slot(comp, label, StateValue::top(), None);
    }
}

/// Setter labels reachable from a prop value handed to an unanalyzable child.
///
/// Chases, transitively: syntactic FnLits, heap closures (`cb && ((v) =>
/// cb(v))` lowers the ternary to a temp var holding a heap `Fn`), spread
/// objects (`<X {...props}/>` — `props.onOpenChange` may be an ancestor's
/// setState), and calls inside those function bodies whose callee resolves
/// to a setter. The child may invoke any function it receives, with any
/// argument, at any time — reachability is decided by escape, not by prop
/// names (TODO.md B).
///
/// The walk is bounded by *identity*, not by a depth budget: `walked` records
/// the `(body, env)` pairs already visited, so every body is entered once and
/// the chase always terminates. The old `depth > 4` cut-off was a budget
/// doing a cycle guard's job — a setter smuggled through a fifth closure was
/// silently missed, and the analysis then concluded the state was stable (a
/// false negative, the forbidden direction).
fn collect_escaping_setters(
    v: &Expr,
    env: &AbstractEnv<StateValue>,
    ctx: &mut AnalysisCtx<StateValue>,
    out: &mut Vec<(ComponentId, crate::ir::types::HookLabel)>,
    walked: &mut HashSet<(usize, Option<ExprId>)>,
) {
    match v {
        Expr::FnLit { body_cfg, .. } => {
            setter_calls_in_cfg(body_cfg, env, None, ctx, out, walked);
        }
        Expr::Var(name) => {
            let Some(EnvVal::Loc {
                sites: Sites { ids, .. },
                ..
            }) = env.lookup_env_val(name)
            else {
                return;
            };
            for id in ids.iter().copied().collect::<Vec<_>>() {
                // A heap closure's calls resolve in the env its body runs in,
                // its captured names bound as a call of it binds them.
                let closure = ctx
                    .heap
                    .get(id)
                    .and_then(|c| closure_env(c, env, ctx.component));
                if let Some((_, body, scope)) = closure {
                    setter_calls_in_cfg(&body, &scope, Some(id), ctx, out, walked);
                } else if let Some(HeapValue::Obj(obj)) = ctx.heap.get(id) {
                    out.extend(obj.values().flat_map(|ev| ev.as_val().setters()));
                }
            }
        }
        Expr::TSAnnotated(inner) => {
            collect_escaping_setters(inner, env, ctx, out, walked);
        }
        Expr::ObjectLit { fields, .. } => {
            for (_, f) in fields {
                collect_escaping_setters(f, env, ctx, out, walked);
            }
        }
        Expr::ArrayLit { elems, .. } => {
            for e in elems {
                collect_escaping_setters(e, env, ctx, out, walked);
            }
        }
        // Deliberately NOT the generic `for_each_child` recursion: only
        // container/function VALUES escape into the child's hands — a call's
        // arguments or an index expression are not part of the prop value.
        _ => {}
    }
}

/// Walk a function body for calls whose callee resolves to a setter, each
/// resolved as the interpreter resolves a call in a body ([`call_targets`]:
/// a name's setter binding, else the setters the callee's value holds —
/// `setN`, `t[1]`, `api.setV`, #286), in `scope`, the env the body runs in:
/// the live env for a function literal, `closure`'s for a heap closure.
///
/// The `(body, closure)` pair is the memo key, not the body alone: the same
/// body reached through another closure runs in another env, so skipping it
/// would lose a setter.
fn setter_calls_in_cfg(
    cfg: &crate::ir::cfg::CFG,
    scope: &AbstractEnv<StateValue>,
    closure: Option<ExprId>,
    ctx: &mut AnalysisCtx<StateValue>,
    out: &mut Vec<(ComponentId, crate::ir::types::HookLabel)>,
    walked: &mut HashSet<(usize, Option<ExprId>)>,
) {
    if !walked.insert((cfg as *const _ as usize, closure)) {
        return;
    }
    cfg.for_each_expr(&mut |e| setter_calls_in_expr(e, scope, closure, ctx, out, walked));
}

fn setter_calls_in_expr(
    e: &Expr,
    scope: &AbstractEnv<StateValue>,
    closure: Option<ExprId>,
    ctx: &mut AnalysisCtx<StateValue>,
    out: &mut Vec<(ComponentId, crate::ir::types::HookLabel)>,
    walked: &mut HashSet<(usize, Option<ExprId>)>,
) {
    match e {
        Expr::Call { fn_, .. } => {
            out.extend(call_targets(&StateValueTransfer, fn_, scope, ctx));
            e.for_each_child(&mut |c| setter_calls_in_expr(c, scope, closure, ctx, out, walked));
        }
        Expr::FnLit { body_cfg, .. } => {
            setter_calls_in_cfg(body_cfg, scope, closure, ctx, out, walked);
        }
        other => {
            other
                .for_each_child(&mut |c| setter_calls_in_expr(c, scope, closure, ctx, out, walked));
        }
    }
}

/// Evaluate an element for its effects. One whose name a scope binds is
/// every type its binding may hold, joined (#392): a name it aliases is the
/// element written in place ([`eval_comp_app`]); a string is a host element,
/// whose props React DOM holds as listeners; the value the binding holds
/// anywhere else is evaluated where the element is — a string there is a
/// host element too, anything else a child the analysis does not see, handed
/// the props as any unseen child is (#325), never a component by the name.
fn eval_element(
    name: &Symbol,
    props_expr: &Expr,
    origin: Option<&ElementOrigin>,
    value: Option<&Expr>,
    span: Option<crate::ir::SourceRange>,
    env: &AbstractEnv<StateValue>,
    ctx: &mut AnalysisCtx<StateValue>,
) {
    let Some(ElementOrigin::Local(leaves)) = origin else {
        return eval_comp_app(name, props_expr, origin, span, env, ctx);
    };
    for leaf in leaves.iter() {
        match leaf {
            ElementLeaf::Host(_) => {}
            ElementLeaf::Named { name, origin } => {
                eval_comp_app(name, props_expr, origin.as_deref(), span, env, ctx)
            }
            ElementLeaf::Value => {
                let host =
                    value.is_some_and(|v| as_str_only(&eval_state_value(v, env, ctx)).is_some());
                if host {
                    continue;
                }
                if let Some(inter) = ctx.inter {
                    if inter.probe {
                        continue;
                    }
                    inter
                        .stats
                        .borrow_mut()
                        .value_component_refs
                        .insert((inter.component, name.clone()));
                }
                havoc_setter_props(props_expr, true, false, env, ctx);
                // The type itself is handed to React, which calls it with the
                // props: a closure it holds (one a hook returns, capturing a
                // setter) runs there, a render included, as an unseen
                // callee's argument does.
                let anchor = match props_expr {
                    Expr::ObjectLit { id, .. } => Some((*id, crate::engine::calls::CALLEE)),
                    _ => None,
                };
                if let Some(v) = value {
                    escape_at(&StateValueTransfer, v, env, ctx, anchor);
                }
            }
        }
    }
}

/// Evaluate a component application for its effects: inline child analysis
/// if inter-component context present.
fn eval_comp_app(
    name: &Symbol,
    props_expr: &Expr,
    origin: Option<&ElementOrigin>,
    span: Option<crate::ir::SourceRange>,
    env: &AbstractEnv<StateValue>,
    ctx: &mut AnalysisCtx<StateValue>,
) {
    if let Some(context) = ctx.query.provided_context(name, origin).cloned()
        && let Expr::ObjectLit { fields, .. } = props_expr
        && !fields
            .iter()
            .any(|(k, _)| crate::ir::expr::is_synthetic_key(k))
    {
        return eval_provider(&context, fields, span, env, ctx);
    }
    // The child is a package's by its import (#389): a name the file imports
    // from no file, whatever the rest of the run resolves, or a program
    // `const` aliasing a member of one, imported through any barrel (#404) —
    // unless a write of the program has a receiver rooted at a package
    // import ([`crate::engine::Handover`]).
    let unseen = match ctx.inter {
        Some(inter) => inter.registry.package_element(name, origin),
        None => matches!(origin, Some(ElementOrigin::Unseen)),
    };
    let package = unseen && ctx.query.packages_intact();
    let Some(inter) = ctx.inter else {
        // Intra-component analysis: every child is unanalyzable, so any
        // setter escaping into props may be invoked with any argument —
        // same argument as the unknown-child branch below (TODO.md B). A
        // pass that only skips the children the program analyses (the
        // post-render pass) leaves them seen.
        let unseen = !ctx.query.resolves_children();
        havoc_setter_props(props_expr, unseen, package, env, ctx);
        return;
    };
    // What this element hands its child, and what the child writes back
    // through it, were recorded when the input above this one was analysed.
    if inter.probe {
        return;
    }

    // Registry lookup. The JSX callee name is only how the child was
    // *written*; who it is, is the `ComponentId` the registry resolves it to,
    // and that id is what the call stack, the call graph, the cache and the
    // results map are all keyed by (ADR-040).
    let child = match inter.registry.resolve_child(name, origin) {
        ChildLookup::Resolved(key) => match inter.registry.id(&key) {
            Some(id) => id,
            // Unreachable: `resolve_child` only answers with a key this
            // registry holds, and every one of those was interned.
            None => return,
        },
        // A child the analysis cannot pin down may invoke any setter it
        // receives, with any argument, at any time (`<Sheet
        // onOpenChange={setOpen}>`). Havoc those state slots — leaving them
        // untouched under-approximates state and fabricates "state is stable"
        // conclusions (TODO.md F4). Resolved children don't need this: their
        // setter calls are modeled precisely by the inter-component analysis.
        //
        // The two unresolved answers are recorded apart because they ask the
        // user for different things: one to widen the run, one to disambiguate
        // the reference (#7).
        unresolved => {
            {
                let mut stats = inter.stats.borrow_mut();
                let refs = match unresolved {
                    ChildLookup::Ambiguous => &mut stats.ambiguous_component_refs,
                    _ => &mut stats.unknown_component_refs,
                };
                refs.insert((inter.component, name.clone()));
            }
            havoc_setter_props(props_expr, true, package, env, ctx);
            return;
        }
    };

    // Recursion guard — before the IR clone, which is not free. The child is
    // not run with what this element hands it: those props are handed to
    // code the analysis does not run here, as an unresolved child's are
    // (#325).
    if inter.is_recursive(child) {
        {
            let mut stats = inter.stats.borrow_mut();
            stats.recursion_cutoffs += 1;
            stats
                .recursive_component_refs
                .insert((inter.component, child));
        }
        havoc_setter_props(props_expr, true, false, env, ctx);
        return;
    }
    // Unreachable — `resolve_child` just resolved it — but an unknown child may
    // invoke any setter it received, so the fallback is the unknown-child one,
    // never a silent skip.
    let Some(child_ir) = inter.registry.ir_of(child).cloned() else {
        havoc_setter_props(props_expr, true, false, env, ctx);
        return;
    };

    // Evaluate props → abstract map (EnvVals, preserving heap Locs for FnLit props)
    let abstract_props_full = eval_props_map(props_expr, env, ctx);
    let profile = crate::profile::phase("child:input");

    // Flatten to StateValues for cache lookup and call graph recording
    let abstract_props: HashMap<Symbol, StateValue> = abstract_props_full
        .iter()
        .map(|(k, ev)| (k.clone(), ev.as_val()))
        .collect();
    // The heap the child receives: everything its props reach, so a closure
    // inside an object prop (`api={{ tick: cb }}`) is callable there (#216).
    let props_heap = ctx.heap.reachable(
        abstract_props_full
            .values()
            .filter_map(EnvVal::locs)
            .flatten()
            .copied(),
    );
    let cache_key = props_cache_key(&abstract_props, &props_heap);
    record_call_site(inter, child, abstract_props, span);
    record_site_input(inter, child, span, &abstract_props_full, &props_heap);
    let passed: Vec<ExprId> = props_heap.iter().map(|(id, _)| *id).collect();
    drop(profile);
    run_child(
        inter,
        child,
        &child_ir,
        &cache_key,
        abstract_props_full,
        props_heap,
        span,
    );
    flow_back(inter, child, &passed, ctx);
}

/// A provider of a context only the program reads (#28): React calls
/// nothing of its `value` and reads nothing of it, and mounts its children,
/// which the props' evaluation analysed. Its `value` reaches the program's
/// consumers through the context's cell, where they read and call it; here
/// it is held by them, which may call what it reaches at any time — the
/// closures run as an escaped closure does, the setters may be written with
/// anything — but no code the analysis does not see receives it.
fn eval_provider(
    context: &crate::ir::ContextId,
    fields: &[(Symbol, Expr)],
    span: Option<crate::ir::SourceRange>,
    env: &AbstractEnv<StateValue>,
    ctx: &mut AnalysisCtx<StateValue>,
) {
    let undefined = Expr::Lit(Prim::Unit);
    let value = fields
        .iter()
        .rev()
        .find(|(k, _)| k == "value")
        .map_or(&undefined, |(_, v)| v);
    let sites = alloc_literal(&StateValueTransfer, value, env, ctx);
    let val = eval_state_value(value, env, ctx);
    let held = sites
        .as_ref()
        .map(|s| ctx.heap.reachable(s.ids.iter().copied()))
        .unwrap_or_default();
    ctx.query.provide(
        context,
        ctx.component,
        span,
        &EnvVal::located(sites.clone(), val.clone()),
        held,
    );
    let mut setters: Vec<(ComponentId, crate::ir::types::HookLabel)> =
        val.setters().into_iter().collect();
    if let Some(sites) = &sites {
        setters.extend(ctx.heap.escape(sites));
    }
    collect_escaping_setters(value, env, ctx, &mut setters, &mut HashSet::new());
    for (owner, label) in setters {
        ctx.write_slot(owner, label, StateValue::top(), None);
    }
}

/// What the child wrote into the objects its props reach — a closure stored
/// in a prop ref's `current` (#270) — is in those objects here too: they are
/// this component's, the child only received them. The child's analysis
/// under the join of every call site's input is in `results`, analysed now
/// or by an earlier site.
fn flow_back(
    inter: &crate::domains::InterCtx<'_>,
    child: ComponentId,
    passed: &[ExprId],
    ctx: &mut AnalysisCtx<StateValue>,
) {
    let _profile = crate::profile::phase("child:flow-back");
    let results = inter.results.borrow();
    let Some(result) = results.get(&child) else {
        return;
    };
    let back = result.heap.reachable(passed.iter().copied());
    *ctx.heap = ctx.heap.join(&back);
}

/// Analyse `child` under this element's input, unless the cache or the
/// stored join of every call site's input already covers it.
fn run_child(
    inter: &crate::domains::InterCtx<'_>,
    child: ComponentId,
    child_ir: &crate::ir::ComponentIR,
    cache_key: &CacheProps,
    abstract_props_full: HashMap<Symbol, EnvVal<StateValue>>,
    props_heap: Heap,
    span: Option<crate::ir::SourceRange>,
) {
    let profile = crate::profile::phase("child:input");
    // Cache lookup (strict equality)
    if inter.cache.borrow().contains(child, cache_key) {
        inter.stats.borrow_mut().cache_hits += 1;
        return;
    }
    inter.stats.borrow_mut().cache_misses += 1;

    // The child's entry in `results` is its analysis under the join of every
    // call site's input (#175): one table slot per child, so the last site
    // must not overwrite the others. A site the stored join covers adds
    // nothing; any other re-runs the child under the new join.
    let input = {
        let mut inputs = inter.inputs.borrow_mut();
        let joined = match inputs.get(&child) {
            Some(stored) if stored.covers(&abstract_props_full, &props_heap) => None,
            Some(stored) => Some(stored.join(&abstract_props_full, &props_heap)),
            None => Some(crate::domains::ChildInput {
                props_id: inter.props_object(child),
                props: abstract_props_full,
                heap: props_heap,
            }),
        };
        if let Some(j) = &joined {
            inputs.insert(child, j.clone());
        }
        joined
    };
    let Some(input) = input else {
        return;
    };
    drop(profile);

    if crate::profile::on() {
        let (line, col) = span.map_or((0, 0), |s| (s.line, s.col));
        crate::profile::site(child, inter.component, line, col);
    }
    let child_result = inter.child(child).analyze_under(child_ir, input);

    // Store result in the program-level results map and cache
    inter.results.borrow_mut().insert(child, child_result);
    inter.cache.borrow_mut().insert(child, cache_key.clone());
}

/// Join one evaluation of an element into what it hands its child
/// ([`crate::domains::InterCtx::site_inputs`]).
fn record_site_input(
    inter: &crate::domains::InterCtx<'_>,
    child: ComponentId,
    span: Option<crate::ir::SourceRange>,
    props: &HashMap<Symbol, EnvVal<StateValue>>,
    heap: &Heap,
) {
    let mut sites = inter.site_inputs.borrow_mut();
    let site = sites
        .entry((child, inter.component, span))
        .or_insert_with(|| crate::domains::ChildInput {
            props_id: inter.props_object(child),
            props: props.clone(),
            heap: heap.clone(),
        });
    if !site.covers(props, heap) {
        *site = site.join(props, heap);
    }
}

/// What a child's analysis depends on, as the cache compares it: the props'
/// values and the contents of the heap they reach — a closure's captured
/// values, an object's members — each under a key of its own kind
/// ([`CacheKey`]). Two renders passing `() => setN(n + 1)` pass the same
/// reference, but the child runs the body under each `n`: a key without
/// the captures answered the first one's result for every later `n`, and
/// the loop it drives was never seen.
fn props_cache_key(props: &HashMap<Symbol, StateValue>, reached: &Heap) -> CacheProps {
    let mut key: CacheProps = props
        .iter()
        .map(|(k, v)| (CacheKey::Prop(k.clone()), v.clone()))
        .collect();
    for (id, hv) in reached.iter() {
        match hv {
            HeapValue::Fn { captured, .. } => key.extend(
                captured
                    .iter()
                    .map(|(v, val)| (CacheKey::Capture(*id, v.clone()), val.clone())),
            ),
            HeapValue::Obj(obj) => {
                key.extend(
                    obj.named
                        .iter()
                        .map(|(m, ev)| (CacheKey::Member(*id, m.clone()), ev.as_val())),
                );
                key.extend(
                    obj.others
                        .iter()
                        .map(|ev| (CacheKey::Others(*id), ev.as_val())),
                );
                if obj.is_open() {
                    key.insert(CacheKey::Open(*id), StateValue::top());
                }
            }
        }
    }
    key
}

/// Evaluate field access: a member read under the field's name.
fn eval_field_access(
    obj: &Expr,
    field: &Symbol,
    env: &AbstractEnv<StateValue>,
    ctx: &mut AnalysisCtx<StateValue>,
) -> StateValue {
    eval_member(obj, Some(field), None, env, ctx)
}

/// A **constant** index is a member read, and the heap answers it exactly as it
/// answers a named one.
///
/// Array destructuring lowers to `IndexAccess` with a literal index — `const
/// [value, setValue] = useAtom(a)` becomes `__arr[0]` / `__arr[1]` — so a
/// tuple-returning hook's per-slot contract becomes reachable through the same
/// per-member map a named member already uses (#37). Before this, every indexed
/// read was ⊤, which is why jotai's setter looked unstable.
///
/// A key that is one string names that member too (`o["k"]`, `o[k]` with `k`
/// one constant, #76). Any other index may select any member: the join of
/// every entry and of what no entry says (#307), so an element that may be a
/// new reference keeps that arm. A negative index is not a member either.
fn eval_index_access(
    arr: &Expr,
    idx: &Expr,
    env: &AbstractEnv<StateValue>,
    ctx: &mut AnalysisCtx<StateValue>,
) -> StateValue {
    let key = member_key(idx, env);
    eval_member(arr, key.as_ref(), Some(idx), env, ctx)
}

/// Read `member` (`None`: a key no constant names, `index` the key
/// expression) off every heap object the receiver may denote — a whole
/// member chain, a name, or a literal, placed as any literal is
/// ([`alloc_literal`], #307) — and, when the receiver may also be something
/// no site places or the key may select a member no entry records, join what
/// the member of anything is (#240).
fn eval_member(
    obj: &Expr,
    member: Option<&Symbol>,
    index: Option<&Expr>,
    env: &AbstractEnv<StateValue>,
    ctx: &mut AnalysisCtx<StateValue>,
) -> StateValue {
    if let Some(m) = member
        && let Some(value) = url_member(obj, m, env, ctx)
    {
        return value;
    }
    let sites = alloc_literal(&StateValueTransfer, obj, env, ctx);
    let (vals, open) = match &sites {
        Some(sites) => {
            let (entries, open) = ctx.heap.members(sites, member.map(String::as_str));
            (entries.into_iter().map(EnvVal::as_val).collect(), open)
        }
        None => (Vec::new(), true),
    };
    let obj_val = eval_state_value(obj, env, ctx);
    // An object a versioned value points to was built at the render that
    // stored it, and is handed back at every later one (#471): a member that
    // was a new reference there moves only at the receiver's own setter
    // events, as below.
    let placed = vals
        .into_iter()
        .reduce(|a: StateValue, b| a.join(&b))
        .map(|mut p| {
            if let Some(held) = obj_val.versioned_reference()
                && p.reference == Stability::PerRender
            {
                p.reference = held;
            }
            p
        });
    if let Some(placed) = placed.as_ref().filter(|_| !open) {
        return placed.clone();
    }
    // A field of a versioned object can change only at the object's own
    // setter events: keep the version labels instead of degrading to ⊤
    // (the field's *kind* stays unknown — every other slot is ⊤). Same
    // no-mutation-during-render assumption as the `StateVal` read-side
    // conversion above; in-place writes have their own diagnostics
    // (`state-mutation`). ADR-017 §Limitations, member-deps. A key no
    // constant names moves with what it is computed from too, which the
    // labels do not say. Neither do they when the member's name is one an
    // accessor of the program defines (#334): where the heap places nothing
    // the read may run it, a call the analysis cannot see, whose result may
    // be new at any read; off a plain object React builds, only one its
    // chain may hold (#336).
    let key = access_key(
        &StateValueTransfer,
        obj,
        sites.as_ref(),
        member.map(String::as_str),
        index,
        env,
        ctx,
    );
    let any = StateValue {
        reference: match member {
            _ if ctx.heap.unseen_accessor(sites.as_ref(), key) => Stability::MayBeFresh,
            Some(_) => obj_val.versioned_reference().unwrap_or(Stability::Unknown),
            None => Stability::Unknown,
        },
        ..StateValue::top()
    };
    placed.map_or(any.clone(), |p| p.join(&any))
}

/// What `member` of the object `obj` builds is when `obj` is `new URL(…)`
/// of the realm's `URL` (#475): each member the URL Standard's `URL` class
/// gives as a `USVString` getter of its prototype (§6.1, "URL class") is a
/// string, and the object holds no own member that could shadow it. The
/// realm's `URL` is the global no file binds, assigns or writes into
/// ([`crate::engine::ModuleScope::builtin_global`]); a replacement through
/// the global object (`window.URL = …`) is not seen (#408).
fn url_member(
    obj: &Expr,
    member: &str,
    env: &AbstractEnv<StateValue>,
    ctx: &AnalysisCtx<StateValue>,
) -> Option<StateValue> {
    const STRINGS: &[&str] = &[
        "href", "origin", "protocol", "username", "password", "host", "hostname", "port",
        "pathname", "search", "hash",
    ];
    let Expr::New { fn_, .. } = obj.peel_ts() else {
        return None;
    };
    let realm = matches!(fn_.peel_ts(), Expr::Var(c) if c == "URL"
        && env.lookup_env_val(c).is_none()
        && ctx.query.builtin_global(c));
    (realm && STRINGS.contains(&member)).then(StateValue::str_top)
}

/// Extract per-prop abstract values from a props expression.
///
/// Every prop carries its evaluated value; a prop that is (or aliases) a
/// literal also carries the allocation sites, so the child can inline a
/// callback prop's body or resolve a member of an object prop — an inline
/// literal (`api={{ tick: cb }}`) is allocated as any literal is (#216).
fn eval_props_map(
    props_expr: &Expr,
    env: &AbstractEnv<StateValue>,
    ctx: &mut AnalysisCtx<StateValue>,
) -> HashMap<Symbol, EnvVal<StateValue>> {
    match props_expr {
        Expr::ObjectLit { fields, .. } => fields
            .iter()
            .map(|(k, v)| {
                let sites = alloc_literal(&StateValueTransfer, v, env, ctx);
                let val = eval_state_value(v, env, ctx);
                (k.clone(), EnvVal::located(sites, val))
            })
            .collect(),
        _ => HashMap::new(),
    }
}

fn record_call_site(
    inter: &crate::domains::InterCtx<'_>,
    callee: ComponentId,
    props: HashMap<Symbol, StateValue>,
    location: Option<crate::ir::SourceRange>,
) {
    use crate::engine::program_result::CallSite;
    inter.call_graph.borrow_mut().add_edge(
        inter.component,
        CallSite {
            callee,
            props,
            location,
            own: None,
            through: Vec::new(),
        },
    );
}

/// Numeric view of an operand for arithmetic, per JS `ToNumber` coercion.
///
/// `Some` only when the value's active slots are within {number, null}:
/// `ToNumber(null) = 0`, so a nullable number stays a precise interval —
/// this is what lets `useState(null)` counters (`setN(n + 1)`) keep widening.
/// `undefined` coerces to NaN and every other kind is unpredictable → `None`.
pub(crate) fn as_arith(v: &StateValue) -> Option<Interval> {
    if v.boolean == BoolVal::Bottom
        && v.str == StrConst::Bottom
        && v.reference == Stability::Bottom
        && !v.undef
        && v.setter == SetterVal::Bottom
        && !v.other
    {
        // NB: a ⊥ interval stays Some(⊥) — a narrowed-dead path must produce
        // ⊥ (joins as a no-op), not fall through to ⊤.
        Some(if v.null {
            v.num.hull(&Interval::point(0.0))
        } else {
            v.num
        })
    } else {
        None
    }
}

/// String view of an operand: `Some` only when the string slot is the only
/// active one (mixed kinds concatenate unpredictably).
fn as_str_only(v: &StateValue) -> Option<&StrConst> {
    if v.num.is_bottom()
        && v.boolean == BoolVal::Bottom
        && v.reference == Stability::Bottom
        && !v.null
        && !v.undef
        && v.setter == SetterVal::Bottom
        && !v.other
        && v.str != StrConst::Bottom
    {
        Some(&v.str)
    } else {
        None
    }
}

fn eval_binop(op: &BinOp, lhs: StateValue, rhs: StateValue) -> StateValue {
    match op {
        BinOp::Add => {
            if let (Some(a), Some(b)) = (as_arith(&lhs), as_arith(&rhs)) {
                return a
                    .add(&b)
                    .map(StateValue::number)
                    .unwrap_or_else(StateValue::top);
            }
            match (as_str_only(&lhs), as_str_only(&rhs)) {
                (Some(StrConst::Set(a)), Some(StrConst::Set(b))) => {
                    let product: BTreeSet<String> = a
                        .iter()
                        .flat_map(|s1| b.iter().map(move |s2| format!("{s1}{s2}")))
                        .collect();
                    StateValue::str_set(product)
                }
                // `+` with a string on either side concatenates (ECMA-262
                // §13.15.3 ApplyStringOrNumericBinaryOperator: after
                // ToPrimitive, a string operand makes it a string), whatever
                // the other is; a conversion that runs code is the
                // operand's (#360), its result still a primitive (#419).
                (Some(_), _) | (_, Some(_)) => StateValue::str_top(),
                _ => StateValue::top(),
            }
        }
        // Exact on the numeric operands the interval domain can follow; where
        // the result may be `NaN` (`∞ − ∞`, `0 × ∞`, `x % 0`, `(−1) ** 0.5`),
        // which no interval holds, it is ⊤ like `/`.
        BinOp::Sub => match (as_arith(&lhs), as_arith(&rhs)) {
            (Some(a), Some(b)) => a
                .sub(&b)
                .map(StateValue::number)
                .unwrap_or_else(StateValue::top),
            _ => StateValue::top(),
        },
        BinOp::Mul => match (as_arith(&lhs), as_arith(&rhs)) {
            (Some(a), Some(b)) => a
                .mul(&b)
                .map(StateValue::number)
                .unwrap_or_else(StateValue::top),
            _ => StateValue::top(),
        },
        BinOp::Div => StateValue::top(),
        BinOp::Mod => match (as_arith(&lhs), as_arith(&rhs)) {
            (Some(a), Some(b)) => a
                .rem(&b)
                .map(StateValue::number)
                .unwrap_or_else(StateValue::top),
            _ => StateValue::top(),
        },
        BinOp::Pow => match (as_arith(&lhs), as_arith(&rhs)) {
            (Some(a), Some(b)) => a
                .pow(&b)
                .map(StateValue::number)
                .unwrap_or_else(StateValue::top),
            _ => StateValue::top(),
        },
        BinOp::And | BinOp::Or => StateValue::top(),
        // Always a boolean, whatever the operands: that alone keeps `num` and
        // `str` at ⊥ so a guard over the result still narrows.
        BinOp::Eq
        | BinOp::Neq
        | BinOp::LooseEq
        | BinOp::LooseNeq
        | BinOp::Lt
        | BinOp::Gt
        | BinOp::Leq
        | BinOp::Geq
        | BinOp::In
        | BinOp::InstanceOf => StateValue::boolean(BoolVal::Top),
        BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr | BinOp::UShr => {
            eval_bitwise(op, &lhs, &rhs)
        }
    }
}

const I32_MIN: f64 = i32::MIN as f64;
const I32_MAX: f64 = i32::MAX as f64;
const U32_MAX: f64 = u32::MAX as f64;

/// The integers in `[lo, hi]`, none of them `-0`: what a bitwise or shift
/// operator returns (`ToInt32(-0)` is `+0`), or a boolean's `ToNumber`.
fn int_range(lo: f64, hi: f64) -> Interval {
    Interval {
        lo,
        hi,
        is_int: true,
        may_neg_zero: false,
    }
}

/// Every value `x` such that `x = ToInt32(_)` — the range every bitwise and
/// shift operator but `>>>` lands in.
fn int32_range() -> Interval {
    int_range(I32_MIN, I32_MAX)
}

/// The `>>>` range: unsigned, so a uint32.
fn uint32_range() -> Interval {
    int_range(0.0, U32_MAX)
}

/// The constant an operand denotes, when it denotes exactly one number.
fn const_of(iv: &Option<Interval>) -> Option<f64> {
    iv.filter(|i| !i.is_bottom() && i.is_point()).map(|i| i.lo)
}

/// A shift distance is taken mod 32, so only its low five bits matter.
fn shift_amount(k: f64) -> Option<u32> {
    (k.is_finite() && k.abs() < 1e9).then(|| (k as i64).rem_euclid(32) as u32)
}

/// Bitwise and shift operators.
///
/// JS coerces *both* operands to int32 (uint32 for `>>>`) whatever they are, so
/// the result is always a number in a known range — which no operand check is
/// needed to claim. That floor alone beats ⊤: it puts the string, boolean and
/// reference components at ⊥, so a downstream guard can still narrow on the
/// result. Constant operands tighten it further, exactly where React code
/// actually uses these (`flags & MASK`, `hash >>> 0`, `i << 1`).
fn eval_bitwise(op: &BinOp, lhs: &StateValue, rhs: &StateValue) -> StateValue {
    // A ⊥ operand is an unreachable path: the result stays ⊥ rather than
    // widening back to a live range.
    if lhs.is_bottom_value() || rhs.is_bottom_value() {
        return StateValue::bottom();
    }
    let l = as_arith(lhs);
    let r = as_arith(rhs);
    let in_i32 = |i: &Interval| !i.is_bottom() && i.lo >= I32_MIN && i.hi <= I32_MAX;

    let refined = match op {
        // `x & mask` can only keep bits the mask has: with a non-negative
        // constant mask the result is in `[0, mask]`. Either side may be it.
        BinOp::BitAnd => const_of(&r)
            .or_else(|| const_of(&l))
            .filter(|m| (0.0..=I32_MAX).contains(m))
            .map(|m| int_range(0.0, m)),
        // `x | y` and `x ^ y` on non-negative operands cannot set a bit above
        // the highest one either operand could have.
        BinOp::BitOr | BinOp::BitXor => match (&l, &r) {
            (Some(a), Some(b)) if in_i32(a) && in_i32(b) && a.lo >= 0.0 && b.lo >= 0.0 => {
                Some(int_range(0.0, all_ones_above(a.hi.max(b.hi))))
            }
            _ => None,
        },
        // `x << k` with a constant shift: multiply the bounds, and keep the
        // result only when neither can wrap past int32 (a wrap makes the
        // operation non-monotone, so the bounds would no longer bound it).
        BinOp::Shl => match (&l, const_of(&r).and_then(shift_amount)) {
            (Some(a), Some(k)) if in_i32(a) => {
                let f = (1u64 << k) as f64;
                let (lo, hi) = (a.lo * f, a.hi * f);
                (lo >= I32_MIN && hi <= I32_MAX).then_some(int_range(lo, hi))
            }
            _ => None,
        },
        // `x >> k` is a floor-division by `2^k` on int32 — monotone, so the
        // bounds carry straight through.
        BinOp::Shr => match (&l, const_of(&r).and_then(shift_amount)) {
            (Some(a), Some(k)) if in_i32(a) => {
                let f = (1u64 << k) as f64;
                Some(int_range((a.lo / f).floor(), (a.hi / f).floor()))
            }
            _ => None,
        },
        // `x >>> k` is unsigned: whatever `x` is, the result fits in the low
        // `32 - k` bits.
        BinOp::UShr => const_of(&r)
            .and_then(shift_amount)
            .map(|k| int_range(0.0, (u32::MAX >> k) as f64)),
        _ => None,
    };

    StateValue::number(refined.unwrap_or_else(|| match op {
        BinOp::UShr => uint32_range(),
        _ => int32_range(),
    }))
}

/// The smallest `2^n - 1` that is at least `m` — the largest value any bitwise
/// OR/XOR of non-negative operands bounded by `m` can produce.
fn all_ones_above(m: f64) -> f64 {
    if m <= 0.0 {
        return 0.0;
    }
    let bits = (m.max(1.0).log2().floor() as u32 + 1).min(31);
    ((1u64 << bits) - 1) as f64
}

fn eval_unary(op: &UnaryOp, val: StateValue) -> StateValue {
    match op {
        UnaryOp::Neg => match as_arith(&val) {
            Some(i) => StateValue::number(i.neg()),
            None => StateValue::top(),
        },
        UnaryOp::Not => {
            // Boolean-only operand inverts precisely; anything else is Top.
            if val.num.is_bottom()
                && val.str == StrConst::Bottom
                && val.reference == Stability::Bottom
                && !val.null
                && !val.undef
                && val.setter == SetterVal::Bottom
                && !val.other
            {
                match val.boolean {
                    BoolVal::True => StateValue::boolean(BoolVal::False),
                    BoolVal::False => StateValue::boolean(BoolVal::True),
                    _ => StateValue::boolean(BoolVal::Top),
                }
            } else {
                StateValue::top()
            }
        }
        // `typeof x` is *always* a string, and an exact one whenever the operand
        // has a single inhabited kind. That exactness is what makes
        // `typeof x === "string"` a narrowable guard instead of `BoolVal::Top`.
        UnaryOp::TypeOf => {
            if val.is_bottom_value() {
                return StateValue::bottom();
            }
            match val.typeof_name() {
                Some(name) => StateValue::str_singleton(name.to_string()),
                None => StateValue::str_top(),
            }
        }
        // `~x` is `-(ToInt32(x) + 1)` — decreasing, so the bounds swap. Outside
        // int32 the coercion wraps and monotonicity is gone; the int32 range is
        // still guaranteed.
        UnaryOp::BitNot => {
            if val.is_bottom_value() {
                return StateValue::bottom();
            }
            let refined = as_arith(&val).filter(|i| !i.is_bottom()).and_then(|i| {
                (i.lo >= I32_MIN && i.hi <= I32_MAX)
                    .then_some(int_range(-i.hi.ceil() - 1.0, -i.lo.floor() - 1.0))
            });
            StateValue::number(refined.unwrap_or_else(int32_range))
        }
        // Unary `+` is `ToNumber`, not the identity: `+"5"` is the number 5 and
        // `+true` is 1. Anything that could coerce to `NaN` (an unparseable
        // string, `undefined`, an object) is ⊤ — the interval domain has no
        // `NaN`.
        UnaryOp::Plus => match as_arith(&val) {
            Some(i) => StateValue::number(i),
            None => coerce_to_number(&val).unwrap_or_else(StateValue::top),
        },
        // A string or a symbol, which the domain does not model.
        UnaryOp::ToKey | UnaryOp::Unknown => StateValue::top(),
    }
}

/// `ToNumber` for the operands `as_arith` refuses: a boolean is 0 or 1, and a
/// known string is its parse — but only when *every* string in the set parses,
/// since one `NaN` makes the whole result unrepresentable.
fn coerce_to_number(val: &StateValue) -> Option<StateValue> {
    if val.is_bottom_value() {
        return Some(StateValue::bottom());
    }
    if val.typeof_name() == Some("boolean") {
        return Some(StateValue::number(match val.boolean {
            BoolVal::True => Interval::point(1.0),
            BoolVal::False => Interval::point(0.0),
            _ => int_range(0.0, 1.0),
        }));
    }
    if let Some(StrConst::Set(set)) = as_str_only(val) {
        let mut acc: Option<Interval> = None;
        for s in set.iter() {
            let n: f64 = s.trim().parse().ok()?;
            if !n.is_finite() {
                return None;
            }
            let p = Interval::point(n);
            acc = Some(match acc {
                Some(a) => a.hull(&p),
                None => p,
            });
        }
        return acc.map(StateValue::number);
    }
    None
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::domains::{
        AnalysisCtx,
        interp::exec_body,
        stores::{AbstractEnv, Heap, MemoStore, StateStore},
    };
    use crate::ir::{
        cfg::{BasicBlock, CFG, Edge, EdgeKind, Terminator},
        expr::Prim,
    };

    fn empty() -> (
        AbstractEnv<StateValue>,
        StateStore<StateValue>,
        MemoStore<StateValue>,
    ) {
        (
            AbstractEnv::bottom(),
            StateStore::bottom(),
            MemoStore::new(),
        )
    }

    fn single_block_cfg(stmts: Vec<Stmt>, ret: Expr) -> CFG {
        crate::test_support::single_block_cfg_term(stmts, Terminator::Return(ret, None))
    }

    // ── eval_expr ─────────────────────────────────────────────────────────────

    #[test]
    fn eval_int_literal() {
        let (env, mut state, memo) = empty();
        let mut heap = Heap::new();
        assert_eq!(
            StateValueTransfer.eval_expr(
                &Expr::Lit(Prim::Int(5)),
                &env,
                &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
            ),
            StateValue::number(Interval::point(5.0))
        );
    }

    #[test]
    fn eval_bool_literal() {
        let (env, mut state, memo) = empty();
        let mut heap = Heap::new();
        assert_eq!(
            StateValueTransfer.eval_expr(
                &Expr::Lit(Prim::Bool(true)),
                &env,
                &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
            ),
            StateValue::boolean(BoolVal::True)
        );
    }

    #[test]
    fn eval_object_is_unstable_reference() {
        let (env, mut state, memo) = empty();
        let mut heap = Heap::new();
        assert_eq!(
            StateValueTransfer.eval_expr(
                &Expr::ObjectLit {
                    id: crate::ir::types::ExprId(0),
                    fields: vec![]
                },
                &env,
                &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
            ),
            StateValue::reference(Stability::PerRender)
        );
    }

    /// `JSON.parse` and `structuredClone` allocate only where their result
    /// is an object (#306): `JSON.parse("1")` is `1`, `structuredClone(1)`
    /// is `1`. A clone of an object is a new reference, alone.
    #[test]
    fn a_builtin_that_may_return_a_primitive_is_fresh_only_where_it_is_an_object() {
        let (env, mut state, memo) = empty();
        let mut heap = Heap::new();
        let mut ctx = AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap);
        let call = |fn_: Expr, args: Vec<Expr>| Expr::Call {
            id: crate::ir::expr::SYNTHETIC_CALL,
            fn_: Box::new(fn_),
            args,
        };
        let parse = Expr::FieldAccess {
            obj: Box::new(Expr::Var("JSON".to_string())),
            field: "parse".to_string(),
        };
        let clone = Expr::Var("structuredClone".to_string());
        let text = Expr::Lit(Prim::String("1".to_string()));
        let one = Expr::Lit(Prim::Int(1));
        let obj = Expr::ObjectLit {
            id: crate::ir::types::ExprId(0),
            fields: vec![],
        };
        let mut eval = |e: Expr| StateValueTransfer.eval_expr(&e, &env, &mut ctx);

        let parsed = eval(call(parse.clone(), vec![text.clone()]));
        assert!(!parsed.is_unstable_reference_only(), "{parsed:?}");
        assert!(parsed.is_unstable_reference_when_object(), "{parsed:?}");
        assert!(!parsed.num.is_bottom() && parsed.null && !parsed.undef);

        // A reviver may return anything, a stable reference included.
        let revived = eval(call(parse, vec![text, one.clone()]));
        assert_eq!(revived.reference, Stability::MayBeFresh);
        assert!(!revived.is_unstable_reference_when_object());

        let cloned = eval(call(clone.clone(), vec![one]));
        assert_eq!(cloned, StateValue::number(Interval::point(1.0)));
        let cloned = eval(call(clone, vec![obj]));
        assert!(cloned.is_unstable_reference_only(), "{cloned:?}");
    }

    #[test]
    fn eval_binop_add_numbers() {
        let (env, mut state, memo) = empty();
        let mut heap = Heap::new();
        let expr = Expr::BinOp {
            op: BinOp::Add,
            lhs: Box::new(Expr::Lit(Prim::Int(3))),
            rhs: Box::new(Expr::Lit(Prim::Int(4))),
        };
        assert_eq!(
            StateValueTransfer.eval_expr(
                &expr,
                &env,
                &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap)
            ),
            StateValue::number(Interval::point(7.0))
        );
    }

    #[test]
    fn eval_binop_add_state_plus_one_uses_state_interval() {
        let (env, mut state, memo) = empty();
        state.update(0, StateValue::number(Interval::point(2.0)));
        let mut heap = Heap::new();
        let expr = Expr::BinOp {
            op: BinOp::Add,
            lhs: Box::new(Expr::StateVal(0)),
            rhs: Box::new(Expr::Lit(Prim::Int(1))),
        };
        assert_eq!(
            StateValueTransfer.eval_expr(
                &expr,
                &env,
                &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap)
            ),
            StateValue::number(Interval::point(3.0))
        );
    }

    /// `i % k` with a constant `k` is the index-cycling idiom: a non-negative
    /// integer dividend lands in `[0, k-1]`.
    #[test]
    fn eval_binop_mod_by_constant_cycles_the_index() {
        assert_eq!(
            eval_binop(&BinOp::Mod, num(0.0, f64::INFINITY), num(3.0, 3.0)),
            num(0.0, 2.0)
        );
        // Sign follows the dividend, and a small dividend bounds it further:
        // `-4 % 4` is `-0` (#208).
        let r = eval_binop(&BinOp::Mod, num(-5.0, 1.0), num(4.0, 4.0));
        assert_eq!((r.num.lo, r.num.hi), (-3.0, 1.0));
        assert!(r.num.neg_zero());
    }

    /// `-0` is the negation of `0`, which `Object.is` tells from `0`: a
    /// negated zero is not the single value a literal `0` is (#208).
    #[test]
    fn a_negated_zero_is_not_a_single_value() {
        let zero = StateValue::number(Interval::point(0.0));
        assert!(zero.is_single_value());
        let neg = eval_unary(&UnaryOp::Neg, zero.clone());
        assert!(!neg.is_single_value());
        assert_ne!(neg, zero);
        assert!(!neg.is_same_value(&neg));
        assert!(!neg.varying_primitives().is_bottom_value());
        assert_eq!(neg.to_stability(), Stability::PerRender);
    }

    /// A divisor that may be zero makes the result `NaN`, which no interval
    /// holds: ⊤, not a number.
    #[test]
    fn eval_binop_mod_by_possible_zero_is_top() {
        assert_eq!(
            eval_binop(&BinOp::Mod, num(0.0, 9.0), num(0.0, 3.0)),
            StateValue::top()
        );
        assert_eq!(
            eval_binop(&BinOp::Mod, num(0.0, 9.0), StateValue::top()),
            StateValue::top()
        );
    }

    /// `**` on non-negative operands is exact from the corners; a negative base
    /// (`NaN` with a fractional exponent) is ⊤.
    #[test]
    fn eval_binop_pow_is_exact_on_the_non_negative_quadrant() {
        assert_eq!(
            eval_binop(&BinOp::Pow, num(2.0, 3.0), num(2.0, 2.0)),
            num(4.0, 9.0)
        );
        assert_eq!(
            eval_binop(&BinOp::Pow, num(0.0, 1.0), num(0.0, 4.0)),
            num(0.0, 1.0)
        );
        assert_eq!(
            eval_binop(&BinOp::Pow, num(-2.0, 3.0), num(2.0, 2.0)),
            StateValue::top()
        );
    }

    /// `0 × ∞` and `∞ − ∞` are `NaN`: ⊤, never the ⊥ the corner folds used to
    /// give, which silently killed every value computed from it (#217).
    #[test]
    fn eval_binop_nan_from_infinite_bounds_is_top_not_bottom() {
        let widened = num(f64::NEG_INFINITY, f64::INFINITY);
        assert_eq!(
            eval_binop(&BinOp::Mul, num(0.0, 0.0), widened.clone()),
            StateValue::top()
        );
        assert_eq!(
            eval_binop(&BinOp::Add, widened.clone(), widened.clone()),
            StateValue::top()
        );
        assert_eq!(
            eval_binop(&BinOp::Sub, widened.clone(), widened.clone()),
            StateValue::top()
        );
        // One bounded side keeps the widened counter a number.
        assert_eq!(
            eval_binop(&BinOp::Add, num(0.0, f64::INFINITY), num(1.0, 1.0)),
            num(1.0, f64::INFINITY)
        );
    }

    /// `in` and `instanceof` are always booleans: nothing else is known, but
    /// `num` and `str` stay ⊥, so a guard over them still narrows.
    #[test]
    fn eval_binop_in_and_instanceof_are_booleans() {
        for op in [BinOp::In, BinOp::InstanceOf] {
            assert_eq!(
                eval_binop(&op, StateValue::str_top(), StateValue::top()),
                StateValue::boolean(BoolVal::Top)
            );
        }
    }

    #[test]
    fn eval_unary_unknown_is_top() {
        // `~`, `typeof` and `+` used to lower to their own operand, so `~5`
        // evaluated to `5`. Unmodeled coercions must be ⊤, never the identity.
        let value = eval_unary(&UnaryOp::Unknown, StateValue::number(Interval::point(5.0)));

        assert_eq!(value, StateValue::top());
    }

    fn num(lo: f64, hi: f64) -> StateValue {
        StateValue::number(Interval {
            lo,
            hi,
            is_int: true,
            may_neg_zero: false,
        })
    }

    /// The floor every bitwise operator gets for free: a number in int32 range.
    /// ⊤ threw that away, so `str`, `boolean` and the reference component were
    /// all live on a value that can only ever be a number.
    #[test]
    fn bitwise_of_unknown_operands_is_still_an_int32() {
        let value = eval_binop(&BinOp::BitOr, StateValue::top(), StateValue::top());
        assert_eq!(value, num(i32::MIN as f64, i32::MAX as f64));
        assert!(value.str == StrConst::Bottom && value.boolean == BoolVal::Bottom);
    }

    #[test]
    fn unsigned_shift_of_unknown_operands_is_a_uint32() {
        let value = eval_binop(&BinOp::UShr, StateValue::top(), StateValue::top());
        assert_eq!(value, num(0.0, u32::MAX as f64));
    }

    #[test]
    fn bitwise_and_with_a_constant_mask_is_bounded_by_it() {
        assert_eq!(
            eval_binop(&BinOp::BitAnd, StateValue::top(), num(7.0, 7.0)),
            num(0.0, 7.0)
        );
        // Either side may be the mask.
        assert_eq!(
            eval_binop(&BinOp::BitAnd, num(255.0, 255.0), StateValue::top()),
            num(0.0, 255.0)
        );
    }

    #[test]
    fn constant_shifts_move_the_bounds() {
        assert_eq!(
            eval_binop(&BinOp::Shl, num(1.0, 4.0), num(2.0, 2.0)),
            num(4.0, 16.0)
        );
        assert_eq!(
            eval_binop(&BinOp::Shr, num(8.0, 9.0), num(1.0, 1.0)),
            num(4.0, 4.0)
        );
        assert_eq!(
            eval_binop(&BinOp::Shr, num(-3.0, -3.0), num(1.0, 1.0)),
            num(-2.0, -2.0)
        );
        assert_eq!(
            eval_binop(&BinOp::UShr, StateValue::top(), num(24.0, 24.0)),
            num(0.0, 255.0)
        );
    }

    /// A shift that would wrap past int32 is not monotone, so the bounds no
    /// longer bound it — fall back to the range floor rather than claim them.
    #[test]
    fn a_wrapping_shift_falls_back_to_the_int32_range() {
        assert_eq!(
            eval_binop(&BinOp::Shl, num(1.0, 1.0), num(31.0, 31.0)),
            num(i32::MIN as f64, i32::MAX as f64)
        );
    }

    /// An unreachable operand must stay unreachable: widening ⊥ back to a live
    /// range would resurrect a path the narrowing killed.
    #[test]
    fn bitwise_on_a_bottom_operand_stays_bottom() {
        let value = eval_binop(&BinOp::BitAnd, StateValue::bottom(), num(1.0, 1.0));
        assert!(value.is_bottom_value(), "got {value:?}");
    }

    /// #419: `+` with a string on either side is a string, whatever the
    /// other operand is, so `typeof` of it is exactly `"string"`.
    #[test]
    fn a_concatenation_with_a_string_is_a_string() {
        let s = || StateValue::str_singleton("px".to_string());
        for other in [StateValue::top(), num(0.0, 9.0), StateValue::undefined()] {
            let sum = eval_binop(&BinOp::Add, other.clone(), s());
            assert_eq!(sum, StateValue::str_top(), "{other:?} + 'px'");
            assert_eq!(eval_binop(&BinOp::Add, s(), other), StateValue::str_top());
            assert_eq!(
                eval_unary(&UnaryOp::TypeOf, sum),
                StateValue::str_singleton("string".to_string())
            );
        }
        assert_eq!(
            eval_binop(&BinOp::Add, StateValue::top(), StateValue::top()),
            StateValue::top()
        );
    }

    #[test]
    fn bitwise_not_is_minus_x_minus_one() {
        assert_eq!(eval_unary(&UnaryOp::BitNot, num(5.0, 5.0)), num(-6.0, -6.0));
        assert_eq!(eval_unary(&UnaryOp::BitNot, num(0.0, 3.0)), num(-4.0, -1.0));
        assert_eq!(
            eval_unary(&UnaryOp::BitNot, StateValue::top()),
            num(i32::MIN as f64, i32::MAX as f64)
        );
    }

    /// `typeof x === "string"` is a real guard shape: an exact string makes it
    /// narrowable, `StrConst::Top` only makes it a boolean.
    #[test]
    fn typeof_is_exact_for_a_single_inhabited_kind() {
        assert_eq!(
            eval_unary(&UnaryOp::TypeOf, num(1.0, 9.0)),
            StateValue::str_singleton("number".to_string())
        );
        assert_eq!(
            eval_unary(&UnaryOp::TypeOf, StateValue::str_top()),
            StateValue::str_singleton("string".to_string())
        );
        assert_eq!(
            eval_unary(&UnaryOp::TypeOf, StateValue::boolean(BoolVal::Top)),
            StateValue::str_singleton("boolean".to_string())
        );
        assert_eq!(
            eval_unary(&UnaryOp::TypeOf, StateValue::undefined()),
            StateValue::str_singleton("undefined".to_string())
        );
        // `typeof null === "object"` — that is JavaScript.
        assert_eq!(
            eval_unary(&UnaryOp::TypeOf, StateValue::null()),
            StateValue::str_singleton("object".to_string())
        );
        // A reference is an object *or* a function: no exact answer, but still
        // a string.
        assert_eq!(
            eval_unary(
                &UnaryOp::TypeOf,
                StateValue::reference(Stability::PerRender)
            ),
            StateValue::str_top()
        );
        // Several kinds: unknown content, still a string.
        assert_eq!(
            eval_unary(&UnaryOp::TypeOf, StateValue::top()),
            StateValue::str_top()
        );
    }

    /// Unary `+` is `ToNumber`, not the identity — `+"5"` is the number 5.
    #[test]
    fn unary_plus_coerces_to_a_number() {
        assert_eq!(
            eval_unary(&UnaryOp::Plus, StateValue::str_singleton("5".to_string())),
            num(5.0, 5.0)
        );
        assert_eq!(
            eval_unary(&UnaryOp::Plus, StateValue::boolean(BoolVal::True)),
            num(1.0, 1.0)
        );
        assert_eq!(eval_unary(&UnaryOp::Plus, num(2.0, 4.0)), num(2.0, 4.0));
        // `+"abc"` is NaN, which the interval domain cannot hold.
        assert_eq!(
            eval_unary(&UnaryOp::Plus, StateValue::str_singleton("abc".to_string())),
            StateValue::top()
        );
    }

    #[test]
    fn eval_unary_not_true_is_false() {
        let (env, mut state, memo) = empty();
        let mut heap = Heap::new();
        let expr = Expr::UnaryOp {
            op: UnaryOp::Not,
            arg: Box::new(Expr::Lit(Prim::Bool(true))),
        };
        assert_eq!(
            StateValueTransfer.eval_expr(
                &expr,
                &env,
                &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap)
            ),
            StateValue::boolean(BoolVal::False)
        );
    }

    #[test]
    fn eval_string_literal_gives_singleton() {
        let (env, mut state, memo) = empty();
        let mut heap = Heap::new();
        let v = StateValueTransfer.eval_expr(
            &Expr::Lit(Prim::String("dark".into())),
            &env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );
        assert_eq!(v, StateValue::str_singleton("dark".to_string()));
    }

    // ── escaping setters ──────────────────────────────────────────────────────

    /// A setter nested deeper than the old `depth > 4` budget was silently
    /// missed, so the state read as stable — a false negative. Termination now
    /// comes from visiting each body once, so nesting costs nothing.
    #[test]
    fn a_deeply_nested_escaping_setter_is_still_found() {
        let (env, mut state, memo) = empty();
        let mut heap = Heap::new();

        // `() => setN(1)`, wrapped in six levels of object literal.
        let call_setter = single_block_cfg(
            vec![Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::StateSetter(0)),
                    args: vec![Expr::Lit(Prim::Int(1))],
                },
                None,
            )],
            Expr::Lit(Prim::Unit),
        );
        let mut value = Expr::FnLit {
            id: crate::ir::types::ExprId(0),
            params: vec![],
            body_cfg: Arc::new(call_setter),
        };
        for depth in 0..6 {
            value = Expr::ObjectLit {
                id: crate::ir::types::ExprId(depth + 1),
                fields: vec![("nested".to_string(), value)],
            };
        }

        let mut found = Vec::new();
        collect_escaping_setters(
            &value,
            &env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
            &mut found,
            &mut HashSet::new(),
        );
        assert_eq!(found, vec![(crate::test_support::C, 0)], "six levels deep");
    }

    // ── exec_stmt / setter ────────────────────────────────────────────────────

    #[test]
    fn exec_setter_call_updates_state() {
        let (mut env, mut state, memo) = empty();
        let mut heap = Heap::new();
        StateValueTransfer.exec_stmt(
            &Stmt::Let {
                var: "setN".to_string(),
                rhs: Expr::StateSetter(0),
                span: None,
            },
            &mut env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );
        StateValueTransfer.exec_stmt(
            &Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setN".to_string())),
                    args: vec![Expr::Lit(Prim::Int(42))],
                },
                None,
            ),
            &mut env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );
        assert_eq!(state.get(0), StateValue::number(Interval::point(42.0)));
    }

    // ── exec_body / functional updaters ──────────────────────────────────────

    #[test]
    fn functional_updater_increments_state() {
        let (mut env, mut state, memo) = empty();
        state.update(0, StateValue::number(Interval::point(5.0)));
        env.extend("setN".to_string(), StateValue::reference(Stability::Stable));
        env.bind_setter("setN".to_string(), 0);

        let body_cfg = single_block_cfg(
            vec![],
            Expr::BinOp {
                op: BinOp::Add,
                lhs: Box::new(Expr::Var("c".to_string())),
                rhs: Box::new(Expr::Lit(Prim::Int(1))),
            },
        );

        let mut heap = Heap::new();
        StateValueTransfer.exec_stmt(
            &Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setN".to_string())),
                    args: vec![Expr::FnLit {
                        id: crate::ir::types::ExprId(0),
                        params: vec!["c".to_string()],
                        body_cfg: Arc::new(body_cfg),
                    }],
                },
                None,
            ),
            &mut env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );

        assert_eq!(
            state.get(0),
            StateValue::number(Interval {
                lo: 5.0,
                hi: 6.0,
                is_int: true,
                may_neg_zero: false
            })
        );
    }

    /// `() => { if (a) return r1; return r2; }`, or with the `then` side
    /// ending as `then_term` says: `a` is the state boolean of slot 0, `r1`
    /// and `r2` two stable refs.
    fn two_returns_body(then_term: Terminator) -> (CFG, AbstractEnv<StateValue>) {
        let mut blocks = std::collections::BTreeMap::new();
        blocks.insert(
            0,
            BasicBlock {
                id: 0,
                stmts: vec![Stmt::Let {
                    var: "a".to_string(),
                    rhs: Expr::StateVal(0),
                    span: None,
                }],
                term: Terminator::Branch {
                    span: None,
                    chain_link: false,
                    cond: Expr::Var("a".to_string()),
                    then_: 1,
                    else_: 2,
                },
            },
        );
        blocks.insert(
            1,
            BasicBlock {
                id: 1,
                stmts: vec![],
                term: then_term,
            },
        );
        blocks.insert(
            2,
            BasicBlock {
                id: 2,
                stmts: vec![],
                term: Terminator::Return(Expr::Var("r2".to_string()), None),
            },
        );
        let cfg = CFG {
            entry: 0,
            blocks,
            edges: vec![
                Edge {
                    from: 0,
                    to: 1,
                    kind: EdgeKind::IfTrue,
                },
                Edge {
                    from: 0,
                    to: 2,
                    kind: EdgeKind::IfFalse,
                },
            ],
        };
        let mut env = AbstractEnv::new();
        env.extend("r1".to_string(), StateValue::reference(Stability::Stable));
        env.extend("r2".to_string(), StateValue::reference(Stability::Stable));
        (cfg, env)
    }

    #[test]
    fn a_return_the_other_side_answers_with_its_own_takes_the_condition() {
        // The body's exit is where the two returns meet: `Stable ⊔ Stable`
        // under a choice `a` makes is `Versioned({a})` (#197).
        let (cfg, env) = two_returns_body(Terminator::Return(Expr::Var("r1".to_string()), None));
        let mut state = StateStore::bottom();
        state.update(0, StateValue::boolean(BoolVal::Top));
        let memo = MemoStore::new();
        let mut heap = Heap::new();
        let ret = exec_body(
            &StateValueTransfer,
            &cfg,
            &env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );
        assert_eq!(
            ret.reference,
            Stability::versioned_by(crate::test_support::C, 0)
        );
    }

    #[test]
    fn a_return_whose_other_side_throws_is_not_selected() {
        // `if (a) throw …; return r2;`: no other value ever comes back, so
        // the return is `r2` in every run that returns — Stable.
        let (cfg, env) = two_returns_body(Terminator::Unreachable);
        let mut state = StateStore::bottom();
        state.update(0, StateValue::boolean(BoolVal::Top));
        let memo = MemoStore::new();
        let mut heap = Heap::new();
        let ret = exec_body(
            &StateValueTransfer,
            &cfg,
            &env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );
        assert_eq!(ret.reference, Stability::Stable);
    }

    #[test]
    fn functional_updater_branch_joins() {
        let (mut env, mut state, memo) = empty();
        state.update(0, StateValue::number(Interval::point(3.0)));
        env.extend("setN".to_string(), StateValue::reference(Stability::Stable));
        env.bind_setter("setN".to_string(), 0);

        let mut blocks = std::collections::BTreeMap::new();
        blocks.insert(
            0,
            BasicBlock {
                id: 0,
                stmts: vec![],
                term: Terminator::Branch {
                    span: None,
                    chain_link: false,
                    cond: Expr::Lit(Prim::Bool(true)),
                    then_: 1,
                    else_: 2,
                },
            },
        );
        blocks.insert(
            1,
            BasicBlock {
                id: 1,
                stmts: vec![],
                term: Terminator::Return(Expr::Var("c".to_string()), None),
            },
        );
        blocks.insert(
            2,
            BasicBlock {
                id: 2,
                stmts: vec![],
                term: Terminator::Return(Expr::Lit(Prim::Int(0)), None),
            },
        );
        let body_cfg = CFG {
            entry: 0,
            blocks,
            edges: vec![
                Edge {
                    from: 0,
                    to: 1,
                    kind: EdgeKind::IfTrue,
                },
                Edge {
                    from: 0,
                    to: 2,
                    kind: EdgeKind::IfFalse,
                },
            ],
        };

        let mut heap = Heap::new();
        StateValueTransfer.exec_stmt(
            &Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setN".to_string())),
                    args: vec![Expr::FnLit {
                        id: crate::ir::types::ExprId(0),
                        params: vec!["c".to_string()],
                        body_cfg: Arc::new(body_cfg),
                    }],
                },
                None,
            ),
            &mut env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );

        assert_eq!(
            state.get(0),
            StateValue::number(Interval {
                lo: 0.0,
                hi: 3.0,
                is_int: true,
                may_neg_zero: false
            })
        );
    }

    #[test]
    fn a_body_no_run_returns_from_has_no_return_value() {
        // `while (true) {}`: no run reaches a `return`, so the body returns
        // nothing — ⊥, the value of a call that never completes. The loop is
        // solved like any other, not read as ⊤ because it is a loop.
        let mut blocks = std::collections::BTreeMap::new();
        blocks.insert(
            0,
            BasicBlock {
                id: 0,
                stmts: vec![],
                term: Terminator::Jump(0),
            },
        );
        let body_cfg = CFG {
            entry: 0,
            blocks,
            edges: vec![Edge {
                from: 0,
                to: 0,
                kind: EdgeKind::Back,
            }],
        };

        let mut entry_env = AbstractEnv::new();
        entry_env.extend("c".to_string(), StateValue::number(Interval::point(0.0)));
        let mut state = StateStore::bottom();
        let memo = MemoStore::new();

        let mut heap = Heap::new();
        let result = exec_body(
            &StateValueTransfer,
            &body_cfg,
            &entry_env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );
        assert_eq!(result, StateValue::bottom());
    }

    /// Build a `while`-shaped body CFG (`pre → header ⇄ body`; `header → exit`)
    /// whose loop body runs `body_stmts`.
    fn while_loop_body(body_stmts: Vec<Stmt>) -> CFG {
        let mut blocks = std::collections::BTreeMap::new();
        blocks.insert(
            0,
            BasicBlock {
                id: 0,
                stmts: vec![],
                term: Terminator::Jump(1),
            },
        );
        blocks.insert(
            1,
            BasicBlock {
                id: 1,
                stmts: vec![],
                term: Terminator::Branch {
                    span: None,
                    chain_link: false,
                    cond: Expr::Lit(Prim::Bool(true)),
                    then_: 2,
                    else_: 3,
                },
            },
        );
        blocks.insert(
            2,
            BasicBlock {
                id: 2,
                stmts: body_stmts,
                term: Terminator::Jump(1), // back to header
            },
        );
        blocks.insert(
            3,
            BasicBlock {
                id: 3,
                stmts: vec![],
                term: Terminator::Return(Expr::Lit(Prim::Unit), None),
            },
        );
        CFG {
            entry: 0,
            blocks,
            edges: vec![
                Edge {
                    from: 0,
                    to: 1,
                    kind: EdgeKind::Unconditional,
                },
                Edge {
                    from: 1,
                    to: 2,
                    kind: EdgeKind::IfTrue,
                },
                Edge {
                    from: 1,
                    to: 3,
                    kind: EdgeKind::IfFalse,
                },
                Edge {
                    from: 2,
                    to: 1,
                    kind: EdgeKind::Back,
                },
            ],
        }
    }

    fn setter_call(name: &str, arg: Expr) -> Stmt {
        Stmt::ExprStmt(
            Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::Var(name.to_string())),
                args: vec![arg],
            },
            None,
        )
    }

    #[test]
    fn setter_in_while_loop_in_body_fires() {
        // A setter inside a while-loop body must fire (side-effect traversal) even
        // though the body has a back edge; the body's return value is Top.
        let (mut env, mut state, memo) = empty();
        state.update(0, StateValue::number(Interval::point(0.0)));
        env.extend("setN".to_string(), StateValue::reference(Stability::Stable));
        env.bind_setter("setN".to_string(), 0);

        let body_cfg = while_loop_body(vec![setter_call(
            "setN",
            Expr::BinOp {
                op: BinOp::Add,
                lhs: Box::new(Expr::StateVal(0)),
                rhs: Box::new(Expr::Lit(Prim::Int(1))),
            },
        )]);

        let mut heap = Heap::new();
        let ret = exec_body(
            &StateValueTransfer,
            &body_cfg,
            &env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );

        // setN(state[0] + 1) fired once → state[0] grew off the initial point.
        assert_eq!(
            state.get(0),
            StateValue::number(Interval {
                lo: 0.0,
                hi: 1.0,
                is_int: true,
                may_neg_zero: false
            })
        );
        // The exit block returns `undefined`, loop or no loop.
        assert_eq!(ret, StateValue::undefined());
    }

    /// `let acc = 0; while (…) acc = acc + 1; setN(acc)` in a callback: the
    /// write after the loop stores every value the loop may leave in `acc`,
    /// not the one a single pass computes (#21). The single-pass interpreter
    /// stored `[0, 1]`.
    #[test]
    fn a_loop_carried_value_reaches_the_write_after_the_loop() {
        let (mut env, mut state, memo) = empty();
        env.bind_setter("setN".to_string(), 0);
        let mut body_cfg = while_loop_body(vec![Stmt::Assign {
            var: "acc".to_string(),
            rhs: Expr::BinOp {
                op: BinOp::Add,
                lhs: Box::new(Expr::Var("acc".to_string())),
                rhs: Box::new(Expr::Lit(Prim::Int(1))),
            },
            span: None,
        }]);
        body_cfg.blocks.get_mut(&0).unwrap().stmts = vec![Stmt::Let {
            var: "acc".to_string(),
            rhs: Expr::Lit(Prim::Int(0)),
            span: None,
        }];
        body_cfg.blocks.get_mut(&3).unwrap().stmts =
            vec![setter_call("setN", Expr::Var("acc".to_string()))];

        let mut heap = Heap::new();
        exec_body(
            &StateValueTransfer,
            &body_cfg,
            &env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );

        assert_eq!(
            state.get(0),
            StateValue::number(Interval {
                lo: 0.0,
                hi: f64::INFINITY,
                is_int: true,
                may_neg_zero: false
            })
        );
    }

    /// `const s = setN; if (c) s(7)` in a callback: the branch block sees the
    /// alias its predecessor bound. The single-pass interpreter handed a
    /// block its predecessors' *entry* envs, so `s` was unbound there and the
    /// write vanished.
    #[test]
    fn a_setter_alias_bound_before_a_branch_writes_inside_it() {
        let (mut env, mut state, memo) = empty();
        env.bind_setter("setN".to_string(), 0);
        let mut blocks = std::collections::BTreeMap::new();
        blocks.insert(
            0,
            BasicBlock {
                id: 0,
                stmts: vec![Stmt::Let {
                    var: "s".to_string(),
                    rhs: Expr::Var("setN".to_string()),
                    span: None,
                }],
                term: Terminator::Branch {
                    span: None,
                    chain_link: false,
                    cond: Expr::Var("c".to_string()),
                    then_: 1,
                    else_: 2,
                },
            },
        );
        blocks.insert(
            1,
            BasicBlock {
                id: 1,
                stmts: vec![setter_call("s", Expr::Lit(Prim::Int(7)))],
                term: Terminator::Return(Expr::Lit(Prim::Unit), None),
            },
        );
        blocks.insert(
            2,
            BasicBlock {
                id: 2,
                stmts: vec![],
                term: Terminator::Return(Expr::Lit(Prim::Unit), None),
            },
        );
        let body_cfg = CFG {
            entry: 0,
            blocks,
            edges: vec![
                Edge {
                    from: 0,
                    to: 1,
                    kind: EdgeKind::IfTrue,
                },
                Edge {
                    from: 0,
                    to: 2,
                    kind: EdgeKind::IfFalse,
                },
            ],
        };

        let mut heap = Heap::new();
        exec_body(
            &StateValueTransfer,
            &body_cfg,
            &env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );

        assert_eq!(state.get(0), StateValue::number(Interval::point(7.0)));
    }

    #[test]
    fn setter_in_for_loop_in_body_fires() {
        // `for`-shaped body (pre → header ⇄ body → update → header; header → exit).
        // The setter in the body block must fire despite the back edge.
        let (mut env, mut state, memo) = empty();
        state.update(0, StateValue::number(Interval::point(0.0)));
        env.extend("setN".to_string(), StateValue::reference(Stability::Stable));
        env.bind_setter("setN".to_string(), 0);

        let mut blocks = std::collections::BTreeMap::new();
        blocks.insert(
            0,
            BasicBlock {
                id: 0,
                stmts: vec![],
                term: Terminator::Jump(1),
            },
        );
        blocks.insert(
            1,
            BasicBlock {
                id: 1,
                stmts: vec![],
                term: Terminator::Branch {
                    span: None,
                    chain_link: false,
                    cond: Expr::Lit(Prim::Bool(true)),
                    then_: 2,
                    else_: 4,
                },
            },
        );
        blocks.insert(
            2,
            BasicBlock {
                id: 2,
                stmts: vec![setter_call(
                    "setN",
                    Expr::BinOp {
                        op: BinOp::Add,
                        lhs: Box::new(Expr::StateVal(0)),
                        rhs: Box::new(Expr::Lit(Prim::Int(1))),
                    },
                )],
                term: Terminator::Jump(3),
            },
        );
        blocks.insert(
            3,
            BasicBlock {
                id: 3,
                stmts: vec![],
                term: Terminator::Jump(1), // update → header
            },
        );
        blocks.insert(
            4,
            BasicBlock {
                id: 4,
                stmts: vec![],
                term: Terminator::Return(Expr::Lit(Prim::Unit), None),
            },
        );
        let body_cfg = CFG {
            entry: 0,
            blocks,
            edges: vec![
                Edge {
                    from: 0,
                    to: 1,
                    kind: EdgeKind::Unconditional,
                },
                Edge {
                    from: 1,
                    to: 2,
                    kind: EdgeKind::IfTrue,
                },
                Edge {
                    from: 1,
                    to: 4,
                    kind: EdgeKind::IfFalse,
                },
                Edge {
                    from: 2,
                    to: 3,
                    kind: EdgeKind::Unconditional,
                },
                Edge {
                    from: 3,
                    to: 1,
                    kind: EdgeKind::Back,
                },
            ],
        };

        let mut heap = Heap::new();
        let ret = exec_body(
            &StateValueTransfer,
            &body_cfg,
            &env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );

        assert_eq!(
            state.get(0),
            StateValue::number(Interval {
                lo: 0.0,
                hi: 1.0,
                is_int: true,
                may_neg_zero: false
            })
        );
        assert_eq!(ret, StateValue::undefined());
    }

    #[test]
    fn functional_updater_with_loop_returns_its_value_and_inner_setter_fires() {
        // setN(c => { while (..) { setOther(1) }; return c + 1 })
        // The loop does not touch `c`, so the updater returns `c + 1` — the
        // back edge is solved, not read as ⊤ — and the inner setOther for
        // state 1 fires.
        let (mut env, mut state, memo) = empty();
        state.update(0, StateValue::number(Interval::point(5.0)));
        env.extend("setN".to_string(), StateValue::reference(Stability::Stable));
        env.bind_setter("setN".to_string(), 0);
        env.extend(
            "setOther".to_string(),
            StateValue::reference(Stability::Stable),
        );
        env.bind_setter("setOther".to_string(), 1);

        // Reuse the while shape but give block 3 (exit) a real `c + 1` return.
        let mut body_cfg = while_loop_body(vec![setter_call("setOther", Expr::Lit(Prim::Int(1)))]);
        body_cfg.blocks.get_mut(&3).unwrap().term = Terminator::Return(
            Expr::BinOp {
                op: BinOp::Add,
                lhs: Box::new(Expr::Var("c".to_string())),
                rhs: Box::new(Expr::Lit(Prim::Int(1))),
            },
            None,
        );

        let mut heap = Heap::new();
        StateValueTransfer.exec_stmt(
            &Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setN".to_string())),
                    args: vec![Expr::FnLit {
                        id: crate::ir::types::ExprId(0),
                        params: vec!["c".to_string()],
                        body_cfg: Arc::new(body_cfg),
                    }],
                },
                None,
            ),
            &mut env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );

        // c = 5, the updater returns 6 → state[0] = join(5, 6).
        assert_eq!(
            state.get(0),
            StateValue::number(Interval {
                lo: 5.0,
                hi: 6.0,
                is_int: true,
                may_neg_zero: false
            })
        );
        // The inner setOther(1) fired during the side-effect traversal.
        assert_eq!(state.get(1), StateValue::number(Interval::point(1.0)));
    }

    // ── callback traversal ────────────────────────────────────────────────────

    #[test]
    fn then_callback_updates_state() {
        let (mut env, mut state, memo) = empty();
        state.update(0, StateValue::number(Interval::point(0.0)));
        env.extend(
            "setUser".to_string(),
            StateValue::reference(Stability::Stable),
        );
        env.bind_setter("setUser".to_string(), 0);

        let cb_body = single_block_cfg(
            vec![Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setUser".to_string())),
                    args: vec![Expr::Var("u".to_string())],
                },
                None,
            )],
            Expr::Lit(Prim::Unit),
        );
        let stmt = Stmt::ExprStmt(
            Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::FieldAccess {
                    obj: Box::new(Expr::Call {
                        id: crate::ir::expr::SYNTHETIC_CALL,
                        fn_: Box::new(Expr::Var("fetch".to_string())),
                        args: vec![],
                    }),
                    field: "then".to_string(),
                }),
                args: vec![Expr::FnLit {
                    id: crate::ir::types::ExprId(0),
                    params: vec!["u".to_string()],
                    body_cfg: Arc::new(cb_body),
                }],
            },
            None,
        );
        let mut heap = Heap::new();
        StateValueTransfer.exec_stmt(
            &stmt,
            &mut env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );

        assert_eq!(state.get(0), StateValue::top());
    }

    #[test]
    fn set_timeout_callback_updates_state() {
        let (mut env, mut state, memo) = empty();
        env.extend("setN".to_string(), StateValue::reference(Stability::Stable));
        env.bind_setter("setN".to_string(), 0);

        let cb_body = single_block_cfg(
            vec![Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setN".to_string())),
                    args: vec![Expr::Lit(Prim::Int(42))],
                },
                None,
            )],
            Expr::Lit(Prim::Unit),
        );
        let stmt = Stmt::ExprStmt(
            Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::Var("setTimeout".to_string())),
                args: vec![
                    Expr::FnLit {
                        id: crate::ir::types::ExprId(0),
                        params: vec![],
                        body_cfg: Arc::new(cb_body),
                    },
                    Expr::Lit(Prim::Int(1000)),
                ],
            },
            None,
        );
        let mut heap = Heap::new();
        StateValueTransfer.exec_stmt(
            &stmt,
            &mut env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );

        assert_eq!(state.get(0), StateValue::number(Interval::point(42.0)));
    }

    #[test]
    fn then_chain_descends_both_callbacks() {
        let (mut env, mut state, memo) = empty();
        env.extend("setA".to_string(), StateValue::reference(Stability::Stable));
        env.bind_setter("setA".to_string(), 0);
        env.extend("setB".to_string(), StateValue::reference(Stability::Stable));
        env.bind_setter("setB".to_string(), 1);

        let cb_a = single_block_cfg(
            vec![Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setA".to_string())),
                    args: vec![Expr::Lit(Prim::Int(1))],
                },
                None,
            )],
            Expr::Lit(Prim::Unit),
        );
        let cb_b = single_block_cfg(
            vec![Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setB".to_string())),
                    args: vec![Expr::Lit(Prim::Int(2))],
                },
                None,
            )],
            Expr::Lit(Prim::Unit),
        );
        let inner = Expr::Call {
            id: crate::ir::expr::SYNTHETIC_CALL,
            fn_: Box::new(Expr::FieldAccess {
                obj: Box::new(Expr::Var("p".to_string())),
                field: "then".to_string(),
            }),
            args: vec![Expr::FnLit {
                id: crate::ir::types::ExprId(0),
                params: vec![],
                body_cfg: Arc::new(cb_a),
            }],
        };
        let outer = Expr::Call {
            id: crate::ir::expr::SYNTHETIC_CALL,
            fn_: Box::new(Expr::FieldAccess {
                obj: Box::new(inner),
                field: "then".to_string(),
            }),
            args: vec![Expr::FnLit {
                id: crate::ir::types::ExprId(1),
                params: vec![],
                body_cfg: Arc::new(cb_b),
            }],
        };
        let mut heap = Heap::new();
        StateValueTransfer.exec_stmt(
            &Stmt::ExprStmt(outer, None),
            &mut env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );

        assert_eq!(state.get(0), StateValue::number(Interval::point(1.0)));
        assert_eq!(state.get(1), StateValue::number(Interval::point(2.0)));
    }

    #[test]
    fn then_in_let_binding_descends() {
        let (mut env, mut state, memo) = empty();
        env.extend("setN".to_string(), StateValue::reference(Stability::Stable));
        env.bind_setter("setN".to_string(), 0);

        let cb = single_block_cfg(
            vec![Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setN".to_string())),
                    args: vec![Expr::Lit(Prim::Int(7))],
                },
                None,
            )],
            Expr::Lit(Prim::Unit),
        );
        let stmt = Stmt::Let {
            var: "p".to_string(),
            rhs: Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::FieldAccess {
                    obj: Box::new(Expr::Call {
                        id: crate::ir::expr::SYNTHETIC_CALL,
                        fn_: Box::new(Expr::Var("fetch".to_string())),
                        args: vec![],
                    }),
                    field: "then".to_string(),
                }),
                args: vec![Expr::FnLit {
                    id: crate::ir::types::ExprId(0),
                    params: vec![],
                    body_cfg: Arc::new(cb),
                }],
            },
            span: None,
        };
        let mut heap = Heap::new();
        StateValueTransfer.exec_stmt(
            &stmt,
            &mut env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );

        assert_eq!(state.get(0), StateValue::number(Interval::point(7.0)));
    }

    #[test]
    fn subscription_callback_not_descended() {
        let (mut env, mut state, memo) = empty();
        env.extend("setN".to_string(), StateValue::reference(Stability::Stable));
        env.bind_setter("setN".to_string(), 0);

        let cb = single_block_cfg(
            vec![Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setN".to_string())),
                    args: vec![Expr::Lit(Prim::Int(99))],
                },
                None,
            )],
            Expr::Lit(Prim::Unit),
        );
        let stmt = Stmt::ExprStmt(
            Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::FieldAccess {
                    obj: Box::new(Expr::Var("el".to_string())),
                    field: "addEventListener".to_string(),
                }),
                args: vec![
                    Expr::Lit(Prim::String("click".to_string())),
                    Expr::FnLit {
                        id: crate::ir::types::ExprId(0),
                        params: vec![],
                        body_cfg: Arc::new(cb),
                    },
                ],
            },
            None,
        );
        let mut heap = Heap::new();
        StateValueTransfer.exec_stmt(
            &stmt,
            &mut env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );

        assert_eq!(state.get(0), StateValue::bottom());
    }

    #[test]
    fn then_both_args_descended() {
        let (mut env, mut state, memo) = empty();
        env.extend("setA".to_string(), StateValue::reference(Stability::Stable));
        env.bind_setter("setA".to_string(), 0);
        env.extend("setB".to_string(), StateValue::reference(Stability::Stable));
        env.bind_setter("setB".to_string(), 1);

        let on_fulfilled = single_block_cfg(
            vec![Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setA".to_string())),
                    args: vec![Expr::Lit(Prim::Int(1))],
                },
                None,
            )],
            Expr::Lit(Prim::Unit),
        );
        let on_rejected = single_block_cfg(
            vec![Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setB".to_string())),
                    args: vec![Expr::Lit(Prim::Int(2))],
                },
                None,
            )],
            Expr::Lit(Prim::Unit),
        );
        let stmt = Stmt::ExprStmt(
            Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::FieldAccess {
                    obj: Box::new(Expr::Var("p".to_string())),
                    field: "then".to_string(),
                }),
                args: vec![
                    Expr::FnLit {
                        id: crate::ir::types::ExprId(0),
                        params: vec![],
                        body_cfg: Arc::new(on_fulfilled),
                    },
                    Expr::FnLit {
                        id: crate::ir::types::ExprId(1),
                        params: vec![],
                        body_cfg: Arc::new(on_rejected),
                    },
                ],
            },
            None,
        );
        let mut heap = Heap::new();
        StateValueTransfer.exec_stmt(
            &stmt,
            &mut env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );

        assert_eq!(state.get(0), StateValue::number(Interval::point(1.0)));
        assert_eq!(state.get(1), StateValue::number(Interval::point(2.0)));
    }

    #[test]
    fn promise_all_settled_then_cb_descended() {
        let (mut env, mut state, memo) = empty();
        env.extend("setN".to_string(), StateValue::reference(Stability::Stable));
        env.bind_setter("setN".to_string(), 0);

        let cb = single_block_cfg(
            vec![Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setN".to_string())),
                    args: vec![Expr::Lit(Prim::Int(42))],
                },
                None,
            )],
            Expr::Lit(Prim::Unit),
        );
        let stmt = Stmt::ExprStmt(
            Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::FieldAccess {
                    obj: Box::new(Expr::Call {
                        id: crate::ir::expr::SYNTHETIC_CALL,
                        fn_: Box::new(Expr::FieldAccess {
                            obj: Box::new(Expr::Var("Promise".to_string())),
                            field: "allSettled".to_string(),
                        }),
                        args: vec![Expr::ArrayLit {
                            id: crate::ir::types::ExprId(0),
                            elems: vec![Expr::Var("p1".to_string())],
                            arity: Arity::Exact(1),
                            spread_at: vec![],
                        }],
                    }),
                    field: "then".to_string(),
                }),
                args: vec![Expr::FnLit {
                    id: crate::ir::types::ExprId(1),
                    params: vec!["results".to_string()],
                    body_cfg: Arc::new(cb),
                }],
            },
            None,
        );
        let mut heap = Heap::new();
        StateValueTransfer.exec_stmt(
            &stmt,
            &mut env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );

        assert_eq!(state.get(0), StateValue::number(Interval::point(42.0)));
    }

    // ── B5: variable callback resolution ─────────────────────────────────────

    /// `name` bound as `let name = StateSetter(0)` binds it: the setter
    /// label, and the setter as its value — what a closure that captures the
    /// name holds of it (#326).
    fn bind_setter_value(env: &mut AbstractEnv<StateValue>, name: &str) {
        env.extend(
            name.to_string(),
            StateValue::component_setter(crate::test_support::C, 0),
        );
        env.bind_setter(name.to_string(), 0);
    }

    #[test]
    fn var_callback_updates_state() {
        let (mut env, mut state, memo) = empty();
        bind_setter_value(&mut env, "setN");

        let cb_body = single_block_cfg(
            vec![Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setN".to_string())),
                    args: vec![Expr::Lit(Prim::Int(42))],
                },
                None,
            )],
            Expr::Lit(Prim::Unit),
        );
        let let_cb = Stmt::Let {
            var: "cb".to_string(),
            rhs: Expr::FnLit {
                id: crate::ir::types::ExprId(1),
                params: vec![],
                body_cfg: Arc::new(cb_body),
            },
            span: None,
        };
        let call = Stmt::ExprStmt(
            Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::Var("setTimeout".to_string())),
                args: vec![Expr::Var("cb".to_string()), Expr::Lit(Prim::Int(1000))],
            },
            None,
        );

        let mut heap = Heap::new();
        StateValueTransfer.exec_stmt(
            &let_cb,
            &mut env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );
        StateValueTransfer.exec_stmt(
            &call,
            &mut env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );

        assert_eq!(state.get(0), StateValue::number(Interval::point(42.0)));
    }

    #[test]
    fn var_callback_not_descended_without_loc() {
        let (mut env, mut state, memo) = empty();
        env.extend("setN".to_string(), StateValue::reference(Stability::Stable));
        env.bind_setter("setN".to_string(), 0);

        let cb_body = single_block_cfg(
            vec![Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setN".to_string())),
                    args: vec![Expr::Lit(Prim::Int(99))],
                },
                None,
            )],
            Expr::Lit(Prim::Unit),
        );
        env.extend("cb".to_string(), StateValue::reference(Stability::Stable));

        let call = Stmt::ExprStmt(
            Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::Var("myHelper".to_string())),
                args: vec![Expr::Var("cb".to_string())],
            },
            None,
        );
        let mut heap = Heap::new();
        heap.insert(
            crate::ir::types::ExprId(1),
            crate::domains::HeapValue::Fn {
                params: vec![],
                body_cfg: Arc::new(cb_body),
                captured: std::collections::HashMap::new(),
                captured_locs: std::collections::HashMap::new(),
                owner: crate::test_support::C,
                captured_slots: std::collections::HashMap::new(),
                event: false,
            },
        );
        StateValueTransfer.exec_stmt(
            &call,
            &mut env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );

        assert_eq!(state.get(0), StateValue::bottom());
    }

    // ── B6: direct local call inlining ────────────────────────────────────────

    #[test]
    fn direct_local_call_inlined() {
        let (mut env, mut state, memo) = empty();
        bind_setter_value(&mut env, "setUser");

        let load_body = single_block_cfg(
            vec![Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setUser".to_string())),
                    args: vec![Expr::Lit(Prim::Int(7))],
                },
                None,
            )],
            Expr::Lit(Prim::Unit),
        );
        let let_load = Stmt::Let {
            var: "load".to_string(),
            rhs: Expr::FnLit {
                id: crate::ir::types::ExprId(2),
                params: vec![],
                body_cfg: Arc::new(load_body),
            },
            span: None,
        };
        let call_load = Stmt::ExprStmt(
            Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::Var("load".to_string())),
                args: vec![],
            },
            None,
        );

        let mut heap = Heap::new();
        StateValueTransfer.exec_stmt(
            &let_load,
            &mut env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );
        StateValueTransfer.exec_stmt(
            &call_load,
            &mut env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );

        assert_eq!(state.get(0), StateValue::number(Interval::point(7.0)));
    }

    #[test]
    fn set_interval_var_callback_updates_state() {
        let (mut env, mut state, memo) = empty();
        bind_setter_value(&mut env, "setN");

        let cb_body = single_block_cfg(
            vec![Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setN".to_string())),
                    args: vec![Expr::Lit(Prim::Int(5))],
                },
                None,
            )],
            Expr::Lit(Prim::Unit),
        );
        let let_cb = Stmt::Let {
            var: "cb".to_string(),
            rhs: Expr::FnLit {
                id: crate::ir::types::ExprId(20),
                params: vec![],
                body_cfg: Arc::new(cb_body),
            },
            span: None,
        };
        let call = Stmt::ExprStmt(
            Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::Var("setInterval".to_string())),
                args: vec![Expr::Var("cb".to_string()), Expr::Lit(Prim::Int(1000))],
            },
            None,
        );
        let mut heap = Heap::new();
        StateValueTransfer.exec_stmt(
            &let_cb,
            &mut env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );
        StateValueTransfer.exec_stmt(
            &call,
            &mut env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );
        assert_eq!(state.get(0), StateValue::number(Interval::point(5.0)));
    }

    #[test]
    fn for_each_var_callback_updates_state() {
        let (mut env, mut state, memo) = empty();
        bind_setter_value(&mut env, "setN");

        let cb_body = single_block_cfg(
            vec![Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setN".to_string())),
                    args: vec![Expr::Lit(Prim::Int(3))],
                },
                None,
            )],
            Expr::Lit(Prim::Unit),
        );
        let let_update = Stmt::Let {
            var: "update".to_string(),
            rhs: Expr::FnLit {
                id: crate::ir::types::ExprId(21),
                params: vec![],
                body_cfg: Arc::new(cb_body),
            },
            span: None,
        };
        let call = Stmt::ExprStmt(
            Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::FieldAccess {
                    obj: Box::new(Expr::Var("arr".to_string())),
                    field: "forEach".to_string(),
                }),
                args: vec![Expr::Var("update".to_string())],
            },
            None,
        );
        let mut heap = Heap::new();
        StateValueTransfer.exec_stmt(
            &let_update,
            &mut env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );
        StateValueTransfer.exec_stmt(
            &call,
            &mut env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );
        assert_eq!(state.get(0), StateValue::number(Interval::point(3.0)));
    }

    #[test]
    fn nested_var_callbacks_both_executed() {
        let (mut env, mut state, memo) = empty();
        bind_setter_value(&mut env, "setN");

        let inner_body = single_block_cfg(
            vec![Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setN".to_string())),
                    args: vec![Expr::Lit(Prim::Int(9))],
                },
                None,
            )],
            Expr::Lit(Prim::Unit),
        );
        let let_inner = Stmt::Let {
            var: "inner".to_string(),
            rhs: Expr::FnLit {
                id: crate::ir::types::ExprId(30),
                params: vec![],
                body_cfg: Arc::new(inner_body),
            },
            span: None,
        };

        let outer_body = single_block_cfg(
            vec![Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setTimeout".to_string())),
                    args: vec![Expr::Var("inner".to_string()), Expr::Lit(Prim::Int(100))],
                },
                None,
            )],
            Expr::Lit(Prim::Unit),
        );
        let let_outer = Stmt::Let {
            var: "outer".to_string(),
            rhs: Expr::FnLit {
                id: crate::ir::types::ExprId(31),
                params: vec![],
                body_cfg: Arc::new(outer_body),
            },
            span: None,
        };

        let call_outer = Stmt::ExprStmt(
            Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::Var("outer".to_string())),
                args: vec![],
            },
            None,
        );

        let mut heap = Heap::new();
        StateValueTransfer.exec_stmt(
            &let_inner,
            &mut env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );
        StateValueTransfer.exec_stmt(
            &let_outer,
            &mut env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );
        StateValueTransfer.exec_stmt(
            &call_outer,
            &mut env,
            &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
        );
        assert_eq!(state.get(0), StateValue::number(Interval::point(9.0)));
    }

    #[test]
    fn depth_limit_stops_deep_inlining() {
        let (mut env, mut state, memo) = empty();
        env.extend("setN".to_string(), StateValue::reference(Stability::Stable));
        env.bind_setter("setN".to_string(), 0);

        let make_body = |callee: &str| -> Arc<CFG> {
            Arc::new(single_block_cfg(
                vec![Stmt::ExprStmt(
                    Expr::Call {
                        id: crate::ir::expr::SYNTHETIC_CALL,
                        fn_: Box::new(Expr::Var(callee.to_string())),
                        args: vec![],
                    },
                    None,
                )],
                Expr::Lit(Prim::Unit),
            ))
        };

        let setter_body = Arc::new(single_block_cfg(
            vec![Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setN".to_string())),
                    args: vec![Expr::Lit(Prim::Int(1))],
                },
                None,
            )],
            Expr::Lit(Prim::Unit),
        ));

        let stmts = vec![
            Stmt::Let {
                var: "f1".to_string(),
                rhs: Expr::FnLit {
                    id: crate::ir::types::ExprId(40),
                    params: vec![],
                    body_cfg: setter_body,
                },
                span: None,
            },
            Stmt::Let {
                var: "f2".to_string(),
                rhs: Expr::FnLit {
                    id: crate::ir::types::ExprId(41),
                    params: vec![],
                    body_cfg: make_body("f1"),
                },
                span: None,
            },
            Stmt::Let {
                var: "f3".to_string(),
                rhs: Expr::FnLit {
                    id: crate::ir::types::ExprId(42),
                    params: vec![],
                    body_cfg: make_body("f2"),
                },
                span: None,
            },
            Stmt::Let {
                var: "f4".to_string(),
                rhs: Expr::FnLit {
                    id: crate::ir::types::ExprId(43),
                    params: vec![],
                    body_cfg: make_body("f3"),
                },
                span: None,
            },
            Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("f4".to_string())),
                    args: vec![],
                },
                None,
            ),
        ];

        let mut heap = Heap::new();
        for stmt in &stmts {
            StateValueTransfer.exec_stmt(
                stmt,
                &mut env,
                &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
            );
        }
        assert_eq!(state.get(0), StateValue::bottom());
    }

    #[test]
    fn depth_guard_still_holds_with_back_edge() {
        // Same f4 → f3 → f2 → f1 → setN chain as above, but every wrapper body is
        // a loop (back edge). Loop bodies are traversed, so the test confirms (a) it
        // terminates and (b) MAX_INLINE_DEPTH still caps the chain: setN at depth 4
        // is never reached → state stays Bottom.
        let (mut env, mut state, memo) = empty();
        env.extend("setN".to_string(), StateValue::reference(Stability::Stable));
        env.bind_setter("setN".to_string(), 0);

        // A loop body whose single body-block statement calls `callee()`.
        let make_loop_wrapper = |callee: &str| -> Arc<CFG> {
            Arc::new(while_loop_body(vec![Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var(callee.to_string())),
                    args: vec![],
                },
                None,
            )]))
        };

        let stmts = vec![
            Stmt::Let {
                var: "f1".to_string(),
                rhs: Expr::FnLit {
                    id: crate::ir::types::ExprId(40),
                    params: vec![],
                    body_cfg: Arc::new(single_block_cfg(
                        vec![setter_call("setN", Expr::Lit(Prim::Int(1)))],
                        Expr::Lit(Prim::Unit),
                    )),
                },
                span: None,
            },
            Stmt::Let {
                var: "f2".to_string(),
                rhs: Expr::FnLit {
                    id: crate::ir::types::ExprId(41),
                    params: vec![],
                    body_cfg: make_loop_wrapper("f1"),
                },
                span: None,
            },
            Stmt::Let {
                var: "f3".to_string(),
                rhs: Expr::FnLit {
                    id: crate::ir::types::ExprId(42),
                    params: vec![],
                    body_cfg: make_loop_wrapper("f2"),
                },
                span: None,
            },
            Stmt::Let {
                var: "f4".to_string(),
                rhs: Expr::FnLit {
                    id: crate::ir::types::ExprId(43),
                    params: vec![],
                    body_cfg: make_loop_wrapper("f3"),
                },
                span: None,
            },
            Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("f4".to_string())),
                    args: vec![],
                },
                None,
            ),
        ];

        let mut heap = Heap::new();
        for stmt in &stmts {
            StateValueTransfer.exec_stmt(
                stmt,
                &mut env,
                &mut AnalysisCtx::null(crate::test_support::C, &mut state, &memo, &mut heap),
            );
        }
        assert_eq!(state.get(0), StateValue::bottom());
    }
}
