use crate::ir::source_range::SourceRange;
use oxc_ast::ast::*;
use oxc_span::GetSpan;

use std::sync::Arc;

use crate::ir::{
    cfg::{BasicBlock, CFG, EdgeKind, Terminator},
    expr::{
        Accessor, BinOp as IrBinOp, COMPUTED_KEY_PREFIX, Expr, Prim, SPREAD_KEY_PREFIX,
        SummaryValue, UnaryOp as IrUnaryOp, accessor_key,
    },
    hooks::Arity,
    stmt::{MemberKey, Stmt},
    types::BlockId,
};

use super::cfg_builder::{
    BlockBuilder, CtorScope, FnKind, ThisScope, build_construct_cfg, build_expr_fn_body_cfg,
    build_fields_cfg, build_fn_body_cfg, build_member_body_cfg, build_stmts_cfg, handed_out,
    lower_default, super_call,
};

/// An opaque value of unknown kind (⊤). Used for expressions the analysis does
/// not model (exotic operators, `this`/`super`, unhandled syntax). A typed
/// sentinel rather than a magic `Expr::Var("__opaque")`: it evaluates directly
/// to `StateValue::top()` instead of relying on a name lookup missing in the
/// env, so a real user variable can never collide with it and it never shows up
/// as a spurious free-variable capture.
fn opaque() -> Expr {
    Expr::SummaryVal(SummaryValue::Top)
}

/// Lower a computed key (`{ [k]: v }`, `class { [k]() {} }`), which the
/// enclosing composite cannot represent, as a statement of its own: the key
/// converted to a property key ([`IrUnaryOp::ToKey`]), which runs what the
/// conversion of `k` runs (#370), where it is evaluated. Its reads stay
/// visible too: dropping a sub-expression outright is not an
/// over-approximation, the deps rules consume a missing read as "this
/// variable is not used" — a claim, not ignorance.
fn lower_key_for_effect(expr: &Expression, builder: &mut BlockBuilder) {
    let span = builder.span_at(expr.span().start);
    let key = Expr::UnaryOp {
        op: IrUnaryOp::ToKey,
        arg: Box::new(lower_expr(expr, builder)),
    };
    builder.push_stmt(Stmt::ExprStmt(key, span));
}

/// Lower `expr` evaluated for its effect, as the statement `expr;` at `span`.
/// An optional chain whose rest is skipped on a nullish link keeps its last
/// call as that statement, inside the block the chain reaches when nothing is
/// nullish (#301): `cb?.(x);` reads as `cb(x);` under the guard, the shape
/// every statement-level reader of a call already knows.
pub(super) fn lower_expr_stmt(
    expr: &Expression,
    span: Option<SourceRange>,
    builder: &mut BlockBuilder,
) {
    match expr.without_parentheses() {
        Expression::ChainExpression(chain) => {
            lower_chain(chain, ChainUse::Effect(span), builder);
        }
        _ => {
            let lowered = lower_expr(expr, builder);
            builder.push_stmt(Stmt::ExprStmt(lowered, span));
        }
    }
}

/// A field name no source property can produce, so a value kept for its reads
/// is never reachable through a real `FieldAccess`. `collect_escaping_setters`
/// and the free-variable walk visit `ObjectLit` fields by value, not by name,
/// so the value stays fully visible to them. Same device as the JSX spread key.
fn synthetic_key(builder: &mut BlockBuilder, prefix: &str) -> String {
    format!("{prefix}{}", builder.next_expr_id().0)
}

/// The value a rest element binds: a new object or array at every
/// evaluation, holding what the source holds (#295). `{ a, ...rest } = o` is
/// `{ ...o }` with `a` dropped, and `[a, ...rest] = xs` is `[...xs]` with the
/// first entries dropped; keeping them is the sound over-approximation (a
/// superset of the members, each with its value), while binding the source
/// itself claimed `rest` *is* `o`, the same reference at every render.
pub(super) fn rest_copy(source: Expr, array: bool, builder: &mut BlockBuilder) -> Expr {
    if array {
        Expr::ArrayLit {
            id: builder.next_expr_id(),
            elems: vec![source],
            arity: Arity::AtLeast(0),
            spread_at: vec![0],
        }
    } else {
        let key = synthetic_key(builder, SPREAD_KEY_PREFIX);
        Expr::ObjectLit {
            id: builder.next_expr_id(),
            fields: vec![(key, source)],
        }
    }
}

/// The member a property key names when the source spells it: a name, a
/// string, a non-negative integer (`{ 0: a }`, `{ [1]: b }`), or a template
/// with no substitution (#76). `None` for a key only a run can compute.
pub(super) fn property_name(key: &PropertyKey) -> Option<String> {
    match key {
        PropertyKey::StaticIdentifier(k) => Some(k.name.to_string()),
        PropertyKey::StringLiteral(s) => Some(s.value.to_string()),
        PropertyKey::NumericLiteral(n)
            if n.value >= 0.0 && n.value.fract() == 0.0 && n.value <= f64::from(u32::MAX) =>
        {
            Some(format!("{}", n.value as u64))
        }
        PropertyKey::TemplateLiteral(t) if t.expressions.is_empty() => t
            .quasis
            .first()
            .and_then(|q| q.value.cooked.as_ref())
            .map(|c| c.to_string()),
        _ => None,
    }
}

/// Lower a class into an `ObjectLit`: its value, whose
/// [`CONSTRUCT_KEY`](crate::ir::expr::CONSTRUCT_KEY) member is its
/// construction body ([`build_construct_cfg`]), the one a `new` of it runs
/// (#335), and whose static members are kept under synthetic keys.
///
/// An instance is a placed object whose methods and accessors are the
/// class's bodies, `this` bound to it: they are written on it by the
/// construction body, and a member read or call of the instance runs them
/// as any closure the heap places. A static member is code too — dropping
/// the declaration lost every setter call and every capture inside it, so
/// `class X { static m() { setC(1) } }` read as a component that never
/// writes `c` — kept for its reads under a name no real `FieldAccess`
/// resolves to, as an object spread is.
///
/// Shared by the declaration and the expression form so neither can drift.
pub(super) fn lower_class(class: &Class, builder: &mut BlockBuilder) -> Expr {
    let id = builder.next_expr_id();
    let mut fields: Vec<(String, Expr)> = vec![];
    let ctx = builder.ctx.clone();
    // Instance members: `this` is the instance.
    let instance = ctx.member(None);
    let mut methods: Vec<Stmt> = vec![];
    let mut inits: Vec<(MemberKey, Option<&Expression>, oxc_span::Span)> = vec![];
    let mut ctor: Option<&Function> = None;
    let this = || Expr::Var(crate::ir::expr::THIS.to_string());

    // A computed member name (`class X { [k]() {} }`) is an expression that
    // runs where the class is defined, converted to a property key there —
    // its reads and its conversion have to survive.
    let computed_key = |key: &PropertyKey, builder: &mut BlockBuilder| {
        if let PropertyKey::StaticIdentifier(_) | PropertyKey::StringLiteral(_) = key {
            return;
        }
        if let Some(e) = key.as_expression() {
            lower_key_for_effect(e, builder);
        }
    };

    for elem in &class.body.body {
        match elem {
            ClassElement::MethodDefinition(m) if m.kind == MethodDefinitionKind::Constructor => {
                ctor = Some(&m.value);
            }
            ClassElement::MethodDefinition(m) => {
                computed_key(&m.key, builder);
                if let Some(body) = m.value.body.as_deref() {
                    let kind = FnKind::of(m.value.r#async, m.value.generator);
                    let (params, mut body_cfg) = if m.r#static {
                        build_fn_body_cfg(&m.value.params, body, kind, false, &ctx)
                    } else {
                        build_member_body_cfg(&m.value.params, body, kind, &instance)
                    };
                    body_cfg.constructs = false;
                    let fn_id = builder.next_expr_id();
                    let body = Expr::FnLit {
                        id: fn_id,
                        params,
                        body_cfg: Arc::new(body_cfg),
                    };
                    if m.r#static {
                        fields.push((synthetic_key(builder, "[method]"), body));
                    } else {
                        let key = method_key(&m.key, m.kind, builder);
                        methods.push(Stmt::MemberWrite {
                            id: builder.next_call_id(),
                            obj: this(),
                            key,
                            rhs: body,
                            span: builder.span_at(m.span.start),
                        });
                    }
                }
            }
            // `handle = () => setC(1)` — a field initializer is an ordinary
            // expression, and the arrow-bound-method form is the one React
            // class components use everywhere. An instance field's runs at
            // each construction, on the instance; a static one's where the
            // class is defined.
            ClassElement::PropertyDefinition(p) => {
                computed_key(&p.key, builder);
                if p.r#static {
                    if let Some(value) = &p.value {
                        let lowered = lower_static(value, builder);
                        fields.push((synthetic_key(builder, "[field]"), lowered));
                    }
                } else {
                    inits.push((field_key(&p.key), p.value.as_ref(), p.span));
                }
            }
            // `accessor x = v`: a field whose getter and setter the language
            // writes; its initializer is an ordinary expression, as a field's.
            ClassElement::AccessorProperty(a) => {
                computed_key(&a.key, builder);
                if a.r#static {
                    if let Some(value) = &a.value {
                        let lowered = lower_static(value, builder);
                        fields.push((synthetic_key(builder, "[field]"), lowered));
                    }
                } else {
                    inits.push((field_key(&a.key), a.value.as_ref(), a.span));
                }
            }
            // `static { … }` runs where the class is evaluated (#530): a call
            // of a zero-arg body there, rather than its blocks spliced into a
            // half-built expression.
            ClassElement::StaticBlock(b) => {
                let body = Expr::FnLit {
                    id: builder.next_expr_id(),
                    params: vec![],
                    body_cfg: Arc::new(build_stmts_cfg(&b.body, &ctx.static_member())),
                };
                let run = Expr::Call {
                    id: builder.next_call_id(),
                    fn_: Box::new(body),
                    args: vec![],
                };
                fields.push((synthetic_key(builder, "[static]"), run));
            }
            // A type-only index signature erases before anything runs.
            ClassElement::TSIndexSignature(_) => {}
        }
    }

    // `class X extends base()` — the superclass expression runs once, where
    // the class is defined, and a `super(…)` constructs what it evaluated
    // to (#530).
    let parent = class.super_class.as_ref().map(|super_class| {
        let lowered = lower_expr(super_class, builder);
        let parent = match is_name_chain(&lowered) {
            true => lowered,
            false => {
                let base = format!("__base_{}", class.span.start);
                builder.push_stmt(Stmt::Let {
                    var: base.clone(),
                    rhs: lowered,
                    span: builder.span_at(class.span.start),
                });
                Expr::Var(base)
            }
        };
        fields.push((synthetic_key(builder, "[extends]"), parent.clone()));
        parent
    });

    let init = (!inits.is_empty()).then(|| {
        let body_cfg = build_fields_cfg(&inits, &instance);
        Expr::Call {
            id: builder.next_call_id(),
            fn_: Box::new(Expr::FnLit {
                id: builder.next_expr_id(),
                params: vec![],
                body_cfg: Arc::new(body_cfg),
            }),
            args: vec![],
        }
    });
    let properties = ctor
        .into_iter()
        .flat_map(|f| &f.params.items)
        .filter(|p| p.accessibility.is_some() || p.readonly || p.r#override)
        .filter_map(|p| match &p.pattern {
            BindingPattern::BindingIdentifier(id) => Some(id.name.to_string()),
            _ => None,
        })
        .collect();
    let scope = CtorScope {
        parent,
        fields: init,
        properties,
    };
    let (params, body_cfg) = build_construct_cfg(ctor, methods, &ctx.member(Some(scope)));
    fields.push((
        crate::ir::expr::CONSTRUCT_KEY.to_string(),
        Expr::FnLit {
            id: builder.next_expr_id(),
            params,
            body_cfg: Arc::new(body_cfg),
        },
    ));

    Expr::ObjectLit { id, fields }
}

/// A class's static field initializer, where the class is defined: `this` is
/// the class (`LowerCtx::static_member`), not the enclosing body's.
fn lower_static(value: &Expression, builder: &mut BlockBuilder) -> Expr {
    let outer = std::mem::replace(&mut builder.ctx.this, ThisScope::Opaque);
    let lowered = lower_expr(value, builder);
    builder.ctx.this = outer;
    lowered
}

/// A name or a member chain off one (`Base`, `React.Component`).
fn is_name_chain(e: &Expr) -> bool {
    match e {
        Expr::Var(_) => true,
        Expr::FieldAccess { obj, .. } => is_name_chain(obj),
        _ => false,
    }
}

/// The member an instance method or accessor is written under (#335): its
/// name, or the [`accessor_key`] of a getter or a setter. A name no constant
/// spells may be any member.
fn method_key(
    key: &PropertyKey,
    kind: MethodDefinitionKind,
    builder: &mut BlockBuilder,
) -> MemberKey {
    let name = class_member_name(key);
    let half = match kind {
        MethodDefinitionKind::Get => Accessor::Get,
        MethodDefinitionKind::Set => Accessor::Set,
        MethodDefinitionKind::Method | MethodDefinitionKind::Constructor => {
            return match name {
                Some(n) => MemberKey::Field(n),
                None => MemberKey::Index(opaque()),
            };
        }
    };
    let n = builder.next_expr_id().0;
    MemberKey::Field(accessor_key(n, half, name.as_deref()))
}

/// The member an instance field is written under: its name, or any member.
fn field_key(key: &PropertyKey) -> MemberKey {
    match class_member_name(key) {
        Some(n) => MemberKey::Field(n),
        None => MemberKey::Index(opaque()),
    }
}

/// A class member's name: a property's, or `#x` for a private one, as
/// `this.#x` reads it.
fn class_member_name(key: &PropertyKey) -> Option<String> {
    match key {
        PropertyKey::PrivateIdentifier(p) => Some(format!("#{}", p.name)),
        key => property_name(key),
    }
}

// ── Public entry point ────────────────────────────────────────────────────────

/// Lower an Oxc expression to IR.
///
/// Branching expressions (ternary, `&&`, `||`, `??`) split `builder` into new
/// blocks and return a `Var` temp. All other expressions lower structurally.
pub(super) fn lower_expr(expr: &Expression, builder: &mut BlockBuilder) -> Expr {
    match expr {
        // ── Literals ──────────────────────────────────────────────────────────
        Expression::BooleanLiteral(b) => Expr::Lit(Prim::Bool(b.value)),
        Expression::NullLiteral(_) => Expr::Lit(Prim::Null),
        Expression::NumericLiteral(n) => {
            if n.value.fract() == 0.0 && n.value.abs() < i32::MAX as f64 {
                Expr::Lit(Prim::Int(n.value as i32))
            } else {
                Expr::Lit(Prim::Float(n.value))
            }
        }
        Expression::StringLiteral(s) => Expr::Lit(Prim::String(s.value.to_string())),
        Expression::TemplateLiteral(tl) => {
            // Fold quasis and `${…}` interpolations into a left-associated
            // string-concat chain (`"q0" + e0 + "q1" + …`). The concatenated
            // value is irrelevant to the numeric domain, but the chain keeps the
            // reads of every interpolated expression visible to the analysis
            // (deps, captures) — dropping them was a silent read FN.
            let first = tl
                .quasis
                .first()
                .map(|q| q.value.raw.as_str())
                .unwrap_or_default();
            let mut acc = Expr::Lit(Prim::String(first.to_string()));
            for (i, e) in tl.expressions.iter().enumerate() {
                let interp = lower_expr(e, builder);
                acc = Expr::BinOp {
                    op: IrBinOp::Add,
                    lhs: Box::new(acc),
                    rhs: Box::new(interp),
                };
                if let Some(q) = tl.quasis.get(i + 1) {
                    acc = Expr::BinOp {
                        op: IrBinOp::Add,
                        lhs: Box::new(acc),
                        rhs: Box::new(Expr::Lit(Prim::String(q.value.raw.to_string()))),
                    };
                }
            }
            acc
        }

        // ── Identifiers ───────────────────────────────────────────────────────
        Expression::Identifier(id) => {
            if id.name == "undefined" {
                Expr::Lit(Prim::Unit)
            } else {
                Expr::Var(id.name.to_string())
            }
        }
        // `this` in a class's instance member is the instance, the name its
        // construction body binds (#335); `super.m` reads the parent's
        // member, which that body wrote on the same instance. In any other
        // non-arrow function `this` is what the call bound, the same name
        // its preamble binds (#338); an arrow reads its enclosing one's.
        // Anywhere else — and `super` outside a class's instance member, a
        // prototype the analysis does not follow — opaque ⊤.
        Expression::ThisExpression(_) if builder.ctx.this != ThisScope::Opaque => {
            Expr::Var(crate::ir::expr::THIS.to_string())
        }
        Expression::Super(_) if builder.ctx.this == ThisScope::Instance => {
            Expr::Var(crate::ir::expr::THIS.to_string())
        }
        Expression::ThisExpression(_) | Expression::Super(_) => opaque(),

        // ── Arithmetic / comparison ───────────────────────────────────────────
        Expression::BinaryExpression(bin) => Expr::BinOp {
            op: lower_binop(bin.operator),
            lhs: Box::new(lower_expr(&bin.left, builder)),
            rhs: Box::new(lower_expr(&bin.right, builder)),
        },
        Expression::UnaryExpression(un) => {
            // `delete obj.f` is a mutation of `obj`'s pointee, not a read.
            if un.operator == UnaryOperator::Delete
                && let Some((obj, key)) = lower_member_target_expr(&un.argument, builder)
            {
                builder.push_stmt(Stmt::MemberWrite {
                    id: builder.next_call_id(),
                    obj,
                    key,
                    rhs: Expr::Lit(Prim::Unit),
                    span: builder.span_at(un.span.start),
                });
                return Expr::Lit(Prim::Bool(true));
            }
            let arg = lower_expr(&un.argument, builder);
            match un.operator {
                UnaryOperator::UnaryNegation => Expr::UnaryOp {
                    op: IrUnaryOp::Neg,
                    arg: Box::new(arg),
                },
                UnaryOperator::LogicalNot => Expr::UnaryOp {
                    op: IrUnaryOp::Not,
                    arg: Box::new(arg),
                },
                // `void e` is *always* `undefined`, whatever `e` is. Keep `e`
                // as a statement so its reads and side effects survive.
                UnaryOperator::Void => {
                    builder.push_stmt(Stmt::ExprStmt(arg, builder.span_at(un.span.start)));
                    Expr::Lit(Prim::Unit)
                }
                // Coercions, each modelled as itself. Returning `arg` unchanged
                // once aliased them onto the *identity*, which falsifies the
                // value (`~5` is `-6`, not `5`); collapsing them into
                // `Unknown` was sound but threw away that `typeof` is always a
                // string and `~` always an int32.
                UnaryOperator::BitwiseNot => Expr::UnaryOp {
                    op: IrUnaryOp::BitNot,
                    arg: Box::new(arg),
                },
                UnaryOperator::Typeof => Expr::UnaryOp {
                    op: IrUnaryOp::TypeOf,
                    arg: Box::new(arg),
                },
                UnaryOperator::UnaryPlus => Expr::UnaryOp {
                    op: IrUnaryOp::Plus,
                    arg: Box::new(arg),
                },
                _ => Expr::UnaryOp {
                    op: IrUnaryOp::Unknown,
                    arg: Box::new(arg),
                },
            }
        }
        // `i++` / `--i` convert first: `i` becomes `+i ± 1` (a string's `++`
        // is no concatenation, #523), and the value is the converted old
        // value (postfix) or the new one (prefix), held in a temp.
        Expression::UpdateExpression(upd) => match &upd.argument {
            SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => {
                let name = id.name.to_string();
                let step = |operand: Expr| Expr::BinOp {
                    op: match upd.operator {
                        UpdateOperator::Increment => IrBinOp::Add,
                        UpdateOperator::Decrement => IrBinOp::Sub,
                    },
                    lhs: Box::new(operand),
                    rhs: Box::new(Expr::Lit(Prim::Int(1))),
                };
                let old = Expr::UnaryOp {
                    op: IrUnaryOp::Plus,
                    arg: Box::new(Expr::Var(name.clone())),
                };
                let value = builder.fresh_temp(upd.span);
                let (value_rhs, new_rhs) = match upd.prefix {
                    true => (step(old), Expr::Var(value.clone())),
                    false => (old, step(Expr::Var(value.clone()))),
                };
                let span = builder.span_at(upd.span.start);
                builder.push_stmt(Stmt::Let {
                    var: value.clone(),
                    rhs: value_rhs,
                    span,
                });
                builder.push_stmt(Stmt::Assign {
                    var: name,
                    rhs: new_rhs,
                    span,
                });
                Expr::Var(value)
            }
            // `obj.f++` / `arr[i]--`: an in-place write to an untracked cell —
            // the new value is unknown, the mutation of `obj` is the payload.
            SimpleAssignmentTarget::StaticMemberExpression(m) => {
                let obj = lower_expr(&m.object, builder);
                builder.push_stmt(Stmt::MemberWrite {
                    id: builder.next_call_id(),
                    obj,
                    key: MemberKey::Field(m.property.name.to_string()),
                    rhs: opaque(),
                    span: builder.span_at(upd.span.start),
                });
                opaque()
            }
            SimpleAssignmentTarget::ComputedMemberExpression(m) => {
                let obj = lower_expr(&m.object, builder);
                let idx = lower_expr(&m.expression, builder);
                builder.push_stmt(Stmt::MemberWrite {
                    id: builder.next_call_id(),
                    obj,
                    key: MemberKey::Index(idx),
                    rhs: opaque(),
                    span: builder.span_at(upd.span.start),
                });
                opaque()
            }
            // `obj.#f++`, `(obj.f as T)++`: the same write.
            other => {
                let member = match other {
                    SimpleAssignmentTarget::PrivateFieldExpression(p) => Some((
                        lower_expr(&p.object, builder),
                        MemberKey::Field(format!("#{}", p.field.name)),
                    )),
                    other => type_wrapped_target(other)
                        .and_then(|e| lower_member_target_expr(e.get_inner_expression(), builder)),
                };
                if let Some((obj, key)) = member {
                    builder.push_stmt(Stmt::MemberWrite {
                        id: builder.next_call_id(),
                        obj,
                        key,
                        rhs: opaque(),
                        span: builder.span_at(upd.span.start),
                    });
                }
                opaque()
            }
        },

        // ── Short-circuit / ternary → block-splitting ─────────────────────────
        Expression::LogicalExpression(log) => lower_logical(log, builder),
        Expression::ConditionalExpression(cond) => lower_ternary(cond, builder),

        // ── Calls ─────────────────────────────────────────────────────────────
        Expression::CallExpression(call) => lower_call(call, builder),
        // `new` always allocates: an allocating node of its own, so the
        // freshness every proof reads off an object literal is read here too
        // (#158).
        Expression::NewExpression(new_) => {
            let id = builder.next_expr_id();
            let fn_ = lower_expr(&new_.callee, builder);
            let args = lower_arguments(&new_.arguments, builder);
            Expr::New {
                id,
                fn_: Box::new(fn_),
                args,
                ctor: None,
                on_this: false,
            }
        }
        // The tag is called with the site's strings array, one object per
        // call site, then each `${…}` value: each at its own position (#296).
        Expression::TaggedTemplateExpression(t) => Expr::Call {
            id: builder.next_call_id(),
            fn_: Box::new(lower_expr(&t.tag, builder)),
            args: std::iter::once(opaque())
                .chain(t.quasi.expressions.iter().map(|e| lower_expr(e, builder)))
                .collect(),
        },

        // ── Member access ─────────────────────────────────────────────────────
        Expression::ChainExpression(chain) => lower_chain(chain, ChainUse::Value, builder),
        Expression::StaticMemberExpression(m) => Expr::FieldAccess {
            obj: Box::new(lower_expr(&m.object, builder)),
            field: m.property.name.to_string(),
        },
        Expression::ComputedMemberExpression(m) => Expr::IndexAccess {
            arr: Box::new(lower_expr(&m.object, builder)),
            idx: Box::new(lower_expr(&m.expression, builder)),
        },
        Expression::PrivateFieldExpression(p) => Expr::FieldAccess {
            obj: Box::new(lower_expr(&p.object, builder)),
            field: format!("#{}", p.field.name),
        },

        // ── Composites ────────────────────────────────────────────────────────
        Expression::ObjectExpression(obj) => {
            let id = builder.next_expr_id();
            let mut fields: Vec<(String, Expr)> = vec![];
            for prop in &obj.properties {
                match prop {
                    ObjectPropertyKind::ObjectProperty(p) => {
                        let named = property_name(&p.key);
                        let key = match named {
                            // A getter/setter runs code on every read (write):
                            // `o.x` is whatever the body returns, not the
                            // function literal sitting in the property. Kept
                            // under a synthetic key that says which half and
                            // which member (#321): the body stays visible, a
                            // name lookup resolves the member to nothing.
                            _ if p.kind != PropertyKind::Init => {
                                if named.is_none()
                                    && let Some(e) = p.key.as_expression()
                                {
                                    lower_key_for_effect(e, builder);
                                }
                                let kind = match p.kind {
                                    PropertyKind::Set => Accessor::Set,
                                    _ => Accessor::Get,
                                };
                                accessor_key(builder.next_expr_id().0, kind, named.as_deref())
                            }
                            Some(name) => name,
                            // Computed key (`{ [k]: v }`): the key expression
                            // runs and converts (#370), and `v` is still in
                            // the object — under a synthetic name, since the
                            // real one is unknown: it may be any member (#76).
                            None => {
                                if let Some(e) = p.key.as_expression() {
                                    lower_key_for_effect(e, builder);
                                }
                                synthetic_key(builder, COMPUTED_KEY_PREFIX)
                            }
                        };
                        let mut value = lower_expr(&p.value, builder);
                        if (p.method || p.kind != PropertyKind::Init)
                            && let Expr::FnLit { body_cfg, .. } = &mut value
                        {
                            Arc::make_mut(body_cfg).constructs = false;
                        }
                        fields.push((key, value));
                    }
                    // `{ ...opts }` forwards every one of `opts`' fields. Keep
                    // it under a synthetic key exactly as JSX spread does —
                    // dropping it lost the read of `opts` and any setter it
                    // carries.
                    ObjectPropertyKind::SpreadProperty(sp) => {
                        let key = synthetic_key(builder, SPREAD_KEY_PREFIX);
                        let value = lower_expr(&sp.argument, builder);
                        fields.push((key, value));
                    }
                }
            }
            Expr::ObjectLit { id, fields }
        }
        Expression::ArrayExpression(arr) => {
            let id = builder.next_expr_id();
            let mut elems: Vec<Expr> = vec![];
            // Counted separately from `elems`: an elision contributes an entry
            // the lowering cannot represent, and a spread contributes an
            // unknown number under one element. Only the latter makes the
            // length a lower bound.
            let mut entries = 0usize;
            let mut open_ended = false;
            let mut spread_at: Vec<usize> = vec![];
            for el in &arr.elements {
                match el {
                    // `[...items]` holds at least what `items` holds. Index
                    // positions shift, but `IndexAccess` is ⊤ regardless, so
                    // keeping the source as an element claims nothing false
                    // and keeps its reads and setters visible.
                    ArrayExpressionElement::SpreadElement(sp) => {
                        spread_at.push(elems.len());
                        elems.push(lower_expr(&sp.argument, builder));
                        open_ended = true;
                    }
                    ArrayExpressionElement::Elision(_) => entries += 1,
                    other => match other.as_expression() {
                        Some(e) => {
                            elems.push(lower_expr(e, builder));
                            entries += 1;
                        }
                        // Not reachable today (the three arms are total), but a
                        // new element kind must widen the bound, not the count.
                        None => open_ended = true,
                    },
                }
            }
            let arity = if open_ended {
                Arity::AtLeast(entries)
            } else {
                Arity::Exact(entries)
            };
            Expr::ArrayLit {
                id,
                elems,
                arity,
                spread_at,
            }
        }

        // ── Functions ─────────────────────────────────────────────────────────
        Expression::ArrowFunctionExpression(arrow) => {
            let id = builder.next_expr_id();
            let ctx = builder.ctx.clone();
            // Concise body (`x => expr`) carries an implicit return; block body
            // (`x => { ... }`) lowers like any function body.
            let kind = FnKind::of(arrow.r#async, false);
            let (params, body_cfg) = if arrow.expression {
                build_expr_fn_body_cfg(&arrow.params, &arrow.body, kind, &ctx)
            } else {
                build_fn_body_cfg(&arrow.params, &arrow.body, kind, true, &ctx)
            };
            Expr::FnLit {
                id,
                params,
                body_cfg: Arc::new(body_cfg),
            }
        }
        Expression::FunctionExpression(func) => {
            let id = builder.next_expr_id();
            let ctx = builder.ctx.clone();
            let kind = FnKind::of(func.r#async, func.generator);
            let (params, body_cfg) = if let Some(body) = func.body.as_deref() {
                build_fn_body_cfg(&func.params, body, kind, false, &ctx)
            } else {
                (vec![], empty_cfg())
            };
            Expr::FnLit {
                id,
                params,
                body_cfg: Arc::new(body_cfg),
            }
        }

        // ── JSX ───────────────────────────────────────────────────────────────
        Expression::JSXElement(jsx) => lower_jsx_element(jsx, builder),
        Expression::JSXFragment(frag) => lower_jsx_fragment(frag, builder),

        // ── TypeScript wrappers ───────────────────────────────────────────────
        Expression::ParenthesizedExpression(p) => lower_expr(&p.expression, builder),
        Expression::TSAsExpression(ts) => {
            Expr::TSAnnotated(Box::new(lower_expr(&ts.expression, builder)))
        }
        Expression::TSNonNullExpression(ts) => lower_expr(&ts.expression, builder),
        Expression::TSSatisfiesExpression(ts) => lower_expr(&ts.expression, builder),
        Expression::TSTypeAssertion(ts) => lower_expr(&ts.expression, builder),

        // ── Misc ──────────────────────────────────────────────────────────────
        // Assignment is both a value (its RHS) and an effect (the write). Emit
        // the write as `Stmt::Assign` when the target is a plain identifier so
        // reassignments / compound updates flow into the abstract env (loop
        // counters, accumulators). Member targets (`obj.f`, `arr[i]`) emit
        // `Stmt::MemberWrite`: the cell is untracked but the *mutation* of the
        // object is an observable fact (state-mutation rule, heap field update).
        Expression::AssignmentExpression(assign)
            if assign.operator.is_logical()
                && matches!(
                    assign.left,
                    AssignmentTarget::AssignmentTargetIdentifier(_)
                        | AssignmentTarget::StaticMemberExpression(_)
                        | AssignmentTarget::ComputedMemberExpression(_)
                        | AssignmentTarget::PrivateFieldExpression(_)
                ) =>
        {
            lower_logical_assignment(assign, builder)
        }
        Expression::AssignmentExpression(assign) => {
            let rhs_val = lower_expr(&assign.right, builder);
            match assign_target_ident(&assign.left) {
                Some(name) => {
                    // Reconstruct `x op= e` → `x = x op e`, but only for operators
                    // `lower_binop` maps faithfully (Add/Sub/Mul/Div). Other
                    // compounds (%=, **=, bitwise, logical) would alias onto the
                    // wrong IR op → unsound; havoc the target to Top instead.
                    let rhs = if assign.operator.is_assign() {
                        rhs_val
                    } else if let Some(op) = faithful_compound_binop(assign.operator) {
                        Expr::BinOp {
                            op,
                            lhs: Box::new(Expr::Var(name.clone())),
                            rhs: Box::new(rhs_val),
                        }
                    } else {
                        opaque()
                    };
                    builder.push_stmt(Stmt::Assign {
                        var: name.clone(),
                        rhs,
                        span: builder.span_at(assign.span.start),
                    });
                    Expr::Var(name)
                }
                None => match assign_target_member(&assign.left, builder) {
                    Some((obj, key)) => {
                        // Compound ops read the old cell value (untracked → the
                        // written value is unknown); plain `=` writes the RHS.
                        let (rhs, value) = if assign.operator.is_assign() {
                            (rhs_val.clone(), rhs_val)
                        } else {
                            let opaque = opaque();
                            (opaque.clone(), opaque)
                        };
                        builder.push_stmt(Stmt::MemberWrite {
                            id: builder.next_call_id(),
                            obj,
                            key,
                            rhs,
                            span: builder.span_at(assign.span.start),
                        });
                        value
                    }
                    // Destructuring target (`[a, b] = …`, `({ a } = …)`).
                    // Dropping it left every `a`/`b` bound to its *previous*
                    // value — a stale binding is an assertion, not ignorance,
                    // so the write has to be emitted even when the exact value
                    // cannot be tracked.
                    None => {
                        let span = builder.span_at(assign.span.start);
                        lower_assignment_target(&assign.left, rhs_val.clone(), span, builder);
                        rhs_val
                    }
                },
            }
        }
        Expression::SequenceExpression(seq) => {
            // `(a, b, c)` evaluates every operand for its side effects and yields
            // the last. Earlier operands are emitted as `ExprStmt` (exactly like
            // a top-level expression statement) so their setter calls / writes
            // fire — lowering only the last operand dropped them (effect FN).
            let n = seq.expressions.len();
            let mut value = Expr::Lit(Prim::Unit);
            for (i, e) in seq.expressions.iter().enumerate() {
                let lowered = lower_expr(e, builder);
                if i + 1 == n {
                    value = lowered;
                } else {
                    builder.push_stmt(Stmt::ExprStmt(lowered, builder.span_at(e.span().start)));
                }
            }
            value
        }
        Expression::ClassExpression(class) => lower_class(class, builder),
        // `await` splits the block (#117, ADR-035): the statement being
        // lowered, and every statement after it, execute on a later turn of
        // the event loop. Sealing here puts them in the successor, which is
        // what lets the writer walk stamp them `deferred` instead of claiming,
        // falsely, that lexis is execution.
        //
        // The split is skipped when the current block is already sealed: a
        // `return await f()` has nothing left to defer.
        //
        // The value is not the operand: a thenable operand has its `then`
        // called and the await yields what that settles to, which the
        // analysis does not model (an async function's call is a promise,
        // #317). The operand is handed out ([`handed_out`]), which keeps a
        // setter or closure it holds, and the value is unknown.
        Expression::AwaitExpression(aw) => {
            let value = lower_expr(&aw.argument, builder);
            // The awaited expression is evaluated BEFORE the suspension:
            // `await fetch(u)` calls `fetch` synchronously and only then
            // yields. Returning it here would carry it into the enclosing
            // statement, which the split moves into the post-await block — so
            // the call would read as `deferred`, and `deferred` is a claim
            // ("never inside a React phase"), not an over-approximation. Bind
            // it on this side of the edge instead. A bare name or literal has
            // nothing to evaluate, so it is passed through unchanged rather
            // than given a binding no reader wants.
            let value = match value {
                v @ (Expr::Var(_) | Expr::Lit(_)) => v,
                v => {
                    let tmp = builder.fresh_temp(aw.argument.span());
                    // The binding is synthetic, its position is not: everything
                    // the walk finds under `await fetch(…)` takes its witness
                    // from the statement it sits in, and a spanless hoist made
                    // every such row report no line at all (#131).
                    builder.push_stmt(Stmt::Let {
                        var: tmp.clone(),
                        rhs: v,
                        span: builder.span_at(aw.argument.span().start),
                    });
                    Expr::Var(tmp)
                }
            };
            builder.split_at_await();
            handed_out(builder.next_call_id(), value)
        }
        // A `yield` (or `yield*`, which yields every entry of its operand)
        // hands its operand to the generator's consumer, code the analysis
        // does not see; the consumer may never resume it, and resumes it with
        // whatever it passes `next` (#317).
        Expression::YieldExpression(y) => {
            if let Some(e) = &y.argument {
                let value = lower_expr(e, builder);
                let span = builder.span_at(y.span.start);
                let call = handed_out(builder.next_call_id(), value);
                builder.push_stmt(Stmt::ExprStmt(call, span));
            }
            builder.may_stop();
            opaque()
        }

        _ => opaque(),
    }
}

/// Lower a call/`new` argument list. A `...spread` argument is kept, marked
/// [`Expr::Spread`]: what it holds reaches the callee, and no argument from
/// there on has a known position ([`Expr::positional_args`]).
fn lower_arguments(arguments: &[Argument], builder: &mut BlockBuilder) -> Vec<Expr> {
    let mut args = vec![];
    for a in arguments {
        match a {
            Argument::SpreadElement(sp) => {
                args.push(Expr::Spread(Box::new(lower_expr(&sp.argument, builder))));
            }
            other => {
                if let Some(e) = other.as_expression() {
                    args.push(lower_expr(e, builder));
                }
            }
        }
    }
    args
}

/// A callee that is itself a call (`get()(x)`, `makeSetter()(x)`, #46) is
/// bound to a temp first, where it is evaluated — before the arguments, as
/// JavaScript does: the call's value is then a name like any other, which
/// the interpreter binds to what the call returns and every reader of a
/// name's converged value resolves. The temp is named by its source span, so
/// no other body of the component binds it — the offset alone is shared by
/// `get()` and `get()()`, whose temps would be one name bound twice.
fn lower_call(call: &CallExpression, builder: &mut BlockBuilder) -> Expr {
    // `super(…)` in a constructor constructs the parent on `this` (#335).
    if matches!(call.callee, Expression::Super(_)) && builder.ctx.ctor.is_some() {
        let args = lower_arguments(&call.arguments, builder);
        let span = builder.span_at(call.span.start);
        return super_call(args, span, builder);
    }
    let fn_ = lower_expr(&call.callee, builder);
    finish_call(call, fn_, builder)
}

/// Bind a callee that is a call to its `__call_` temp ([`lower_call`]),
/// leave any other value as it is.
fn bind_call_value(value: Expr, at: oxc_span::Span, builder: &mut BlockBuilder) -> Expr {
    if !matches!(value.peel_ts(), Expr::Call { .. }) {
        return value;
    }
    let tmp = format!("__call_{}_{}", at.start, at.end);
    let span = builder.span_at(at.start);
    builder.push_stmt(Stmt::Let {
        var: tmp.clone(),
        rhs: value,
        span,
    });
    Expr::Var(tmp)
}

/// The call `call` once its callee is lowered to `fn_`: the arguments, then
/// the call node.
fn finish_call(call: &CallExpression, fn_: Expr, builder: &mut BlockBuilder) -> Expr {
    let fn_ = bind_call_value(fn_, call.callee.span(), builder);
    let mut args = lower_arguments(&call.arguments, builder);
    // A direct `eval` runs code that may read, call and assign any binding of
    // its scope (#501): each is handed to the call, and may hold anything
    // once it returns.
    let eval = builder.ctx.evals.get(&call.span.start).cloned();
    if let Some(scope) = &eval {
        args.extend(scope.reads.iter().cloned().map(Expr::Var));
    }
    let id = builder.next_call_id();
    if builder.ctx.jsx.scoped_call(call.span.start) {
        builder.ctx.scoped_calls.borrow_mut().insert(id);
    }
    let call_expr = Expr::Call {
        id,
        fn_: Box::new(fn_),
        args,
    };
    let call_expr = match &call.type_arguments {
        Some(params) if !params.params.is_empty() => Expr::TSAnnotated(Box::new(call_expr)),
        _ => call_expr,
    };
    match eval {
        Some(scope) => {
            let value = bind_call_value(call_expr, call.span, builder);
            builder.may_assign_unknown(&scope.writes, builder.span_at(call.span.start));
            value
        }
        None => call_expr,
    }
}

/// How the value of an optional chain is used.
enum ChainUse {
    /// As an operand: the chain's value is a temp, `undefined` when a link
    /// short-circuits.
    Value,
    /// As the statement `chain;` at this span ([`lower_expr_stmt`]).
    Effect(Option<SourceRange>),
}

/// `a?.b.c(x)` / `a?.[i()]` / `f?.(x).y` — an optional chain (#301).
///
/// At the first nullish `?.` link JavaScript skips the whole rest of the
/// chain: a call there, its arguments, a computed index. That rest is lowered
/// in a block reached only when the link's left side is not nullish, the
/// way `??` lowers its right operand:
///
///   current:  Branch(f == null, exit, rest)
///   rest:     Let __tN = f(x); Jump(join)
///   exit:     Let __tN = undefined; Jump(join)
///   join:     Var(__tN)   ← result
///
/// so a call in the skipped part runs on some paths, not on all of them. A
/// link with nothing effectful to its right (`a?.b`, `a?.[i]`, `f()?.x`)
/// branches not: the access evaluates to ⊤ for any receiver that can be
/// nullish, which covers `undefined`, and nothing else is skipped.
fn lower_chain(chain: &ChainExpression, use_: ChainUse, builder: &mut BlockBuilder) -> Expr {
    let mut exit = None;
    let value = lower_chain_element(&chain.expression, &mut exit, builder);
    let Some(exit) = exit else {
        return match use_ {
            ChainUse::Value => value,
            ChainUse::Effect(span) => {
                builder.push_stmt(Stmt::ExprStmt(value, span));
                Expr::Lit(Prim::Unit)
            }
        };
    };
    match use_ {
        ChainUse::Effect(span) => {
            builder.push_stmt(Stmt::ExprStmt(value, span));
            let rest = builder.seal_with(Terminator::Jump(exit));
            builder.add_edge(rest, exit, EdgeKind::Unconditional);
            builder.start_block(exit);
            Expr::Lit(Prim::Unit)
        }
        ChainUse::Value => {
            let tmp = builder.fresh_temp(chain.span);
            let span = builder.span_at(chain.span.start);
            let join = builder.new_block();
            builder.push_stmt(Stmt::Let {
                var: tmp.clone(),
                rhs: value,
                span,
            });
            let rest = builder.seal_with(Terminator::Jump(join));
            builder.add_edge(rest, join, EdgeKind::Unconditional);
            builder.start_block(exit);
            builder.push_stmt(Stmt::Let {
                var: tmp.clone(),
                rhs: Expr::Lit(Prim::Unit),
                span,
            });
            let skipped = builder.seal_with(Terminator::Jump(join));
            builder.add_edge(skipped, join, EdgeKind::Unconditional);
            builder.start_block(join);
            Expr::Var(tmp)
        }
    }
}

/// The outermost link of a chain: nothing sits to its right.
fn lower_chain_element(
    elem: &ChainElement,
    exit: &mut Option<BlockId>,
    builder: &mut BlockBuilder,
) -> Expr {
    match elem {
        ChainElement::CallExpression(call) => lower_chain_call(call, exit, builder),
        ChainElement::TSNonNullExpression(ts) => {
            lower_chain_link(&ts.expression, false, exit, builder)
        }
        ChainElement::StaticMemberExpression(m) => lower_chain_static(m, false, exit, builder),
        ChainElement::ComputedMemberExpression(m) => lower_chain_computed(m, false, exit, builder),
        ChainElement::PrivateFieldExpression(p) => lower_chain_private(p, false, exit, builder),
    }
}

/// A link inside a chain. `effect_right` says whether a call or an
/// effectful index sits to the right of this link, i.e. whether a nullish
/// short-circuit at or left of it skips anything but a read.
fn lower_chain_link(
    expr: &Expression,
    effect_right: bool,
    exit: &mut Option<BlockId>,
    builder: &mut BlockBuilder,
) -> Expr {
    match expr {
        Expression::CallExpression(call) => lower_chain_call(call, exit, builder),
        Expression::StaticMemberExpression(m) => lower_chain_static(m, effect_right, exit, builder),
        Expression::ComputedMemberExpression(m) => {
            lower_chain_computed(m, effect_right, exit, builder)
        }
        Expression::PrivateFieldExpression(p) => {
            lower_chain_private(p, effect_right, exit, builder)
        }
        Expression::TSNonNullExpression(ts) => {
            lower_chain_link(&ts.expression, effect_right, exit, builder)
        }
        // The chain's base (`a` in `a?.b`); a parenthesized `(a?.b)` is a
        // chain of its own, and its short-circuit stops at the parenthesis.
        other => lower_expr(other, builder),
    }
}

fn lower_chain_call(
    call: &CallExpression,
    exit: &mut Option<BlockId>,
    builder: &mut BlockBuilder,
) -> Expr {
    let fn_ = lower_chain_object(&call.callee, call.optional, true, exit, builder);
    finish_call(call, fn_, builder)
}

fn lower_chain_static(
    m: &StaticMemberExpression,
    effect_right: bool,
    exit: &mut Option<BlockId>,
    builder: &mut BlockBuilder,
) -> Expr {
    Expr::FieldAccess {
        obj: Box::new(lower_chain_object(
            &m.object,
            m.optional,
            effect_right,
            exit,
            builder,
        )),
        field: m.property.name.to_string(),
    }
}

fn lower_chain_private(
    p: &PrivateFieldExpression,
    effect_right: bool,
    exit: &mut Option<BlockId>,
    builder: &mut BlockBuilder,
) -> Expr {
    Expr::FieldAccess {
        obj: Box::new(lower_chain_object(
            &p.object,
            p.optional,
            effect_right,
            exit,
            builder,
        )),
        field: format!("#{}", p.field.name),
    }
}

/// `a?.[i]`: reading a name or a literal has no effect to skip, any other
/// index has one.
fn lower_chain_computed(
    m: &ComputedMemberExpression,
    effect_right: bool,
    exit: &mut Option<BlockId>,
    builder: &mut BlockBuilder,
) -> Expr {
    let inert = m.expression.is_literal() || matches!(m.expression, Expression::Identifier(_));
    let arr = lower_chain_object(&m.object, m.optional, effect_right || !inert, exit, builder);
    Expr::IndexAccess {
        arr: Box::new(arr),
        idx: Box::new(lower_expr(&m.expression, builder)),
    }
}

/// The left side of a link, and the link's short-circuit when it is
/// optional and skips something (`guarded`): `Branch(obj == null, exit,
/// rest)`, the lowering continuing in `rest`. The tested value is read again
/// by the rest of the chain, so a value that is not a call-free read (a call,
/// an allocation) is bound to a temp first, a call to its `__call_` temp.
fn lower_chain_object(
    obj: &Expression,
    optional: bool,
    guarded: bool,
    exit: &mut Option<BlockId>,
    builder: &mut BlockBuilder,
) -> Expr {
    let value = lower_chain_link(obj, guarded, exit, builder);
    if !(optional && guarded) {
        return value;
    }
    let at = obj.span();
    let value = match bind_call_value(value, at, builder) {
        v if crate::ir::free_vars::call_free_key(&v).is_some() => v,
        v => {
            let tmp = builder.fresh_temp(at);
            builder.push_stmt(Stmt::Let {
                var: tmp.clone(),
                rhs: v,
                span: builder.span_at(at.start),
            });
            Expr::Var(tmp)
        }
    };
    let exit = *exit.get_or_insert_with(|| builder.new_block());
    let rest = builder.new_block();
    let bid = builder.seal_with(Terminator::Branch {
        cond: nullish_test(value.clone()),
        then_: exit,
        else_: rest,
        span: builder.span_at(at.start),
        chain_link: true,
    });
    builder.add_edge(bid, exit, EdgeKind::IfTrue);
    builder.add_edge(bid, rest, EdgeKind::IfFalse);
    builder.start_block(rest);
    value
}

// ── Block-splitting lowering ──────────────────────────────────────────────────

/// `a ? b : c` splits into three blocks:
///
///   current:  Branch(a, then, else)
///   then:     Let __tN = b; Jump(join)
///   else:     Let __tN = c; Jump(join)
///   join:     Var(__tN)   ← returned
///
/// Analysis correctly joins stability(b) ⊔ stability(c) at the join block.
fn lower_ternary(cond: &ConditionalExpression, builder: &mut BlockBuilder) -> Expr {
    let test = lower_expr(&cond.test, builder);
    let then_id = builder.new_block();
    let else_id = builder.new_block();
    let join_id = builder.new_block();
    let tmp = builder.fresh_temp(cond.span);

    let span = builder.span_at(cond.test.span().start);
    let bid = builder.seal_with(Terminator::Branch {
        cond: test,
        then_: then_id,
        else_: else_id,
        span,
        chain_link: false,
    });
    builder.add_edge(bid, then_id, EdgeKind::IfTrue);
    builder.add_edge(bid, else_id, EdgeKind::IfFalse);

    builder.start_block(then_id);
    let cons_span = builder.span_at(cond.consequent.span().start);
    let cons = lower_expr(&cond.consequent, builder);
    builder.push_stmt(Stmt::Let {
        var: tmp.clone(),
        rhs: cons,
        span: cons_span,
    });
    let t = builder.seal_with(Terminator::Jump(join_id));
    builder.add_edge(t, join_id, EdgeKind::Unconditional);

    builder.start_block(else_id);
    let alt_span = builder.span_at(cond.alternate.span().start);
    let alt = lower_expr(&cond.alternate, builder);
    builder.push_stmt(Stmt::Let {
        var: tmp.clone(),
        rhs: alt,
        span: alt_span,
    });
    let e = builder.seal_with(Terminator::Jump(join_id));
    builder.add_edge(e, join_id, EdgeKind::Unconditional);

    builder.start_block(join_id);
    Expr::Var(tmp)
}

/// Short-circuit logical: `a && b`, `a || b`, `a ?? b`
///
/// `&&`: if a truthy → b, else → a
///   current:  Let __tN = a; Branch(Var(__tN), rhs, join)
///   rhs:      Assign __tN = b; Jump(join)
///   join:     Var(__tN)   ← result
///
/// `||`: if a truthy → a, else → b
///   current:  Let __tN = a; Branch(Var(__tN), join, rhs)
///   rhs:      Assign __tN = b; Jump(join)
///   join:     Var(__tN)   ← result
///
/// `??`: if a nullish → b, else → a
///   current:  Let __tN = a; Branch(__tN == null, rhs, join)
///   rhs:      Assign __tN = b; Jump(join)
///   join:     Var(__tN)   ← result
///
/// `??` tests nullishness, not truthiness, and its branch says so: lowered
/// as `||`, the join side was narrowed truthy and `0 ?? d` lost its `0`, and
/// a guard `!(a ?? b)` was read as "`b` is falsy" where `b` never ran. The
/// test is the loose [`nullish_test`], so the join side holds neither `null`
/// nor `undefined` (#303).
///
/// Pre-declare + Assign: stability(__tN) = stability(a) ⊔ stability(b)
fn lower_logical(log: &LogicalExpression, builder: &mut BlockBuilder) -> Expr {
    let tmp = builder.fresh_temp(log.span);
    let span = builder.span_at(log.left.span().start);
    let left = lower_expr(&log.left, builder);
    builder.push_stmt(Stmt::Let {
        var: tmp.clone(),
        rhs: left,
        span,
    });

    let rhs_id = builder.new_block();
    let join_id = builder.new_block();

    let (cond, then_, else_) = match log.operator {
        // truthy → rhs; falsy → join (keep a)
        LogicalOperator::And => (Expr::Var(tmp.clone()), rhs_id, join_id),
        // truthy → join (keep a); falsy → rhs
        LogicalOperator::Or => (Expr::Var(tmp.clone()), join_id, rhs_id),
        // nullish → rhs; anything else → join (keep a)
        LogicalOperator::Coalesce => (nullish_test(Expr::Var(tmp.clone())), rhs_id, join_id),
    };

    let bid = builder.seal_with(Terminator::Branch {
        cond,
        then_,
        else_,
        span,
        chain_link: false,
    });
    builder.add_edge(bid, then_, EdgeKind::IfTrue);
    builder.add_edge(bid, else_, EdgeKind::IfFalse);

    builder.start_block(rhs_id);
    let right_span = builder.span_at(log.right.span().start);
    let right = lower_expr(&log.right, builder);
    builder.push_stmt(Stmt::Assign {
        var: tmp.clone(),
        rhs: right,
        span: right_span,
    });
    let r = builder.seal_with(Terminator::Jump(join_id));
    builder.add_edge(r, join_id, EdgeKind::Unconditional);

    builder.start_block(join_id);
    Expr::Var(tmp)
}

// ── JSX lowering ──────────────────────────────────────────────────────────────

fn lower_jsx_element(jsx: &JSXElement, builder: &mut BlockBuilder) -> Expr {
    let name = jsx_element_name(&jsx.opening_element.name);
    let lowered: Vec<JsxChild> = jsx
        .children
        .iter()
        .filter_map(|c| lower_jsx_child_value(c, builder))
        .collect();
    let reference = jsx_name_is_reference(&jsx.opening_element.name);
    let (props, prop_spans) = lower_jsx_props(&jsx.opening_element.attributes, !reference, builder);

    if reference {
        // React semantics: nested JSX children ARE `props.children` (#440):
        // one child is that value, several an array of them, as the JSX
        // runtime passes them. Dropping them would erase the whole subtree
        // from the CFG (`<Dialog><Select onValueChange={setX}/></Dialog>`).
        let mut props = props;
        if let Some(value) = children_prop(lowered, builder)
            && let Expr::ObjectLit { fields, .. } = &mut props
        {
            fields.push(("children".to_string(), value));
        }
        let span = builder.span_at(jsx.opening_element.span.start);
        // Who `<Name/>` refers to is settled by the scope at the element
        // first: a name a scope binds is that binding's value, never the
        // file's import or declaration of the name (#392), and the element
        // reads it as the JSX runtime does.
        if let Some(origin) = builder.ctx.jsx.scoped(jsx.opening_element.span.start) {
            return Expr::CompApp {
                name,
                props: Box::new(props),
                span,
                origin: Some(origin.clone()),
                value: Some(Box::new(jsx_name_expr(&jsx.opening_element.name))),
            };
        }
        // Then by this file's imports and its own declarations, and nowhere
        // else — resolving it later, from the bare name, is how a same-named
        // component in an unrelated file came to be inlined in its place
        // (#7).
        // A member name (`<Primitive.Root/>`) is no binding of the file; its
        // root is, and a root imported from code the analysis does not see
        // makes the member that code's too, as it makes a call of
        // `Primitive.run` a package's (#394). A root the program binds leaves
        // the member to resolution by name, as before.
        let origin = builder.ctx.jsx.get(&name).cloned().or_else(|| {
            let root = name.split('.').next().filter(|_| name.contains('.'))?;
            builder
                .ctx
                .jsx
                .get(root)
                .filter(|o| o.program().is_none())
                .cloned()
        });
        Expr::CompApp {
            name,
            props: Box::new(props),
            span,
            origin,
            value: None,
        }
    } else {
        Expr::NativeElem {
            tag: name,
            props: Box::new(props),
            children: lowered.into_iter().filter_map(JsxChild::node).collect(),
            span: builder.span_at(jsx.opening_element.span.start),
            prop_spans,
        }
    }
}

/// Lower JSX attributes to an `ObjectLit`, collecting spans for `onX` props
/// (and a `host` element's `ref`). Returns `(props_expr, prop_spans)` by
/// prop name. A `host` element's props also get its commit calls
/// ([`commit_calls`]).
fn lower_jsx_props(
    attrs: &[JSXAttributeItem],
    host: bool,
    builder: &mut BlockBuilder,
) -> (Expr, Vec<(String, Option<SourceRange>)>) {
    let id = builder.next_expr_id();
    let mut prop_spans: Vec<(String, Option<SourceRange>)> = Vec::new();
    // The `ref`s a host element's commit calls, each with the text it is
    // written as.
    let mut refs: Vec<(Expr, oxc_span::Span)> = Vec::new();
    let mut fields: Vec<(String, Expr)> = attrs
        .iter()
        .map(|attr| match attr {
            JSXAttributeItem::Attribute(a) => {
                let key = match &a.name {
                    JSXAttributeName::Identifier(ident) => ident.name.to_string(),
                    JSXAttributeName::NamespacedName(n) => {
                        format!("{}:{}", n.namespace.name, n.name.name)
                    }
                };
                // Capture span for event-handler props so hook_extractor can set
                // HookEntry::Handler.span without needing the original Oxc AST.
                let commit = host && key == "ref";
                if is_event_prop_key(&key) || commit {
                    prop_spans.push((key.clone(), builder.span_at(a.span.start)));
                }
                let val = match &a.value {
                    Some(JSXAttributeValue::StringLiteral(s)) => {
                        Expr::Lit(Prim::String(s.value.to_string()))
                    }
                    Some(JSXAttributeValue::ExpressionContainer(ec)) => ec
                        .expression
                        .as_expression()
                        .map(|e| lower_expr(e, builder))
                        .unwrap_or(Expr::Lit(Prim::Unit)),
                    Some(JSXAttributeValue::Element(el)) => lower_jsx_element(el, builder),
                    Some(JSXAttributeValue::Fragment(f)) => lower_jsx_fragment(f, builder),
                    None => Expr::Lit(Prim::Bool(true)), // boolean attribute: <Comp disabled />
                };
                // A host `ref` the commit call names: a literal is read off
                // the prop itself (`extract_ref_commits`), anything else must
                // be a name the call can repeat.
                let called = commit && !matches!(val.peel_ts(), Expr::FnLit { .. } | Expr::Lit(_));
                let val = match called {
                    true => {
                        let val = named(val, a.span, builder);
                        let at = match &a.value {
                            Some(JSXAttributeValue::ExpressionContainer(ec)) => {
                                ec.expression.span()
                            }
                            _ => a.span,
                        };
                        refs.push((val.clone(), at));
                        val
                    }
                    false => val,
                };
                (key, val)
            }
            // Keep spreads under a synthetic `...N` key: `<X {...props}/>`
            // forwards every prop — dropping it makes forwarded setters
            // vanish (unknown-child havoc must see them, TODO.md F4).
            // The key can't collide with a real JSX attribute name.
            JSXAttributeItem::SpreadAttribute(s) => {
                let spread_id = builder.next_expr_id();
                let val = lower_expr(&s.argument, builder);
                let val = match host {
                    true => {
                        let val = named(val, s.span, builder);
                        let member = Expr::FieldAccess {
                            obj: Box::new(val.clone()),
                            field: "ref".to_string(),
                        };
                        refs.push((member, s.span));
                        val
                    }
                    false => val,
                };
                (format!("...{}", spread_id.0), val)
            }
        })
        .collect();
    let calls = commit_calls(refs, builder);
    fields.extend(calls);
    (Expr::ObjectLit { id, fields }, prop_spans)
}

/// `value` as a name or a member chain off one: itself, or a temp the
/// statement bound at `at` holds it in.
fn named(value: Expr, at: oxc_span::Span, builder: &mut BlockBuilder) -> Expr {
    if value.peel_ts().name_path() {
        return value;
    }
    let tmp = builder.fresh_temp(at);
    let span = builder.span_at(at.start);
    builder.push_stmt(Stmt::Let {
        var: tmp.clone(),
        rhs: value,
        span,
    });
    Expr::Var(tmp)
}

/// The calls React makes of a host element's `ref` at a commit that attaches
/// it (#412, react-dom 19.3.1 `commitAttachRef`: `ref(instance)`, its result
/// kept as the cleanup), one member of no parameter per `ref` the props may
/// hold that is not a literal: the `ref` prop, and the `ref` member of each
/// spread (React 19 hands a component its `ref` as a prop, which a spread
/// forwards). The node is ⊤: a new one at each mount, and `null` at a
/// detach (`safelyDetachRef`). `refs` are the callees, each with the text
/// a temp holding it is named by.
fn commit_calls(
    refs: Vec<(Expr, oxc_span::Span)>,
    builder: &mut BlockBuilder,
) -> Vec<(String, Expr)> {
    refs.into_iter()
        .enumerate()
        .map(|(i, (callee, at))| {
            // React reads the `ref` off the props and calls it plainly, with
            // no receiver (`ref(instance)`): a member is read into a temp
            // first, so the call hands no object it was read off.
            let (stmts, fn_) = match callee.peel_ts() {
                Expr::Var(_) => (Vec::new(), callee),
                _ => {
                    let tmp = builder.temp_at("__ref", at);
                    let read = Stmt::Let {
                        var: tmp.clone(),
                        rhs: callee,
                        span: None,
                    };
                    (vec![read], Expr::Var(tmp))
                }
            };
            let call = Expr::Call {
                id: builder.next_call_id(),
                fn_: Box::new(fn_),
                args: vec![opaque()],
            };
            let body_cfg = CFG {
                entry: 0,
                blocks: std::iter::once((
                    0,
                    BasicBlock {
                        id: 0,
                        stmts,
                        term: Terminator::Return(call, None),
                    },
                ))
                .collect(),
                edges: Vec::new(),
                constructs: true,
            };
            let commit = Expr::FnLit {
                id: builder.next_expr_id(),
                params: Vec::new(),
                body_cfg: Arc::new(body_cfg),
            };
            (format!("{}{i}", crate::ir::expr::COMMIT_KEY_PREFIX), commit)
        })
        .collect()
}

fn is_event_prop_key(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next() == Some('o')
        && chars.next() == Some('n')
        && chars.next().is_some_and(|c| c.is_ascii_uppercase())
}

/// Whether the JSX transform reads the element name `name` as a reference
/// to a binding (a component, or whatever the binding holds) rather than a
/// host tag string (#410): a plain name by [`super::is_reference_name`], a
/// namespaced name `a:b` never (a string in every transform), and a member
/// name (`<ns.item/>`, whatever its root's case) or `<this/>` always.
pub(super) fn jsx_name_is_reference(name: &JSXElementName) -> bool {
    match name {
        JSXElementName::Identifier(id) => super::is_reference_name(&id.name),
        JSXElementName::IdentifierReference(id) => super::is_reference_name(&id.name),
        JSXElementName::NamespacedName(_) => false,
        JSXElementName::MemberExpression(_) | JSXElementName::ThisExpression(_) => true,
    }
}

/// A JSX element's name read as the expression the JSX runtime evaluates:
/// the variable, or the member chain off it.
fn jsx_name_expr(name: &JSXElementName) -> Expr {
    fn object(obj: &JSXMemberExpressionObject) -> Expr {
        match obj {
            JSXMemberExpressionObject::IdentifierReference(id) => Expr::Var(id.name.to_string()),
            JSXMemberExpressionObject::MemberExpression(m) => Expr::FieldAccess {
                obj: Box::new(object(&m.object)),
                field: m.property.name.to_string(),
            },
            JSXMemberExpressionObject::ThisExpression(_) => {
                Expr::Var(crate::ir::expr::THIS.to_string())
            }
        }
    }
    match name {
        JSXElementName::MemberExpression(m) => Expr::FieldAccess {
            obj: Box::new(object(&m.object)),
            field: m.property.name.to_string(),
        },
        other => Expr::Var(jsx_element_name(other)),
    }
}

pub(super) fn jsx_element_name(name: &JSXElementName) -> String {
    match name {
        JSXElementName::Identifier(id) => id.name.to_string(),
        JSXElementName::IdentifierReference(id) => id.name.to_string(),
        JSXElementName::MemberExpression(m) => {
            format!("{}.{}", jsx_member_obj_name(&m.object), m.property.name)
        }
        JSXElementName::NamespacedName(n) => format!("{}:{}", n.namespace.name, n.name.name),
        JSXElementName::ThisExpression(_) => "this".to_string(),
    }
}

fn jsx_member_obj_name(obj: &JSXMemberExpressionObject) -> String {
    match obj {
        JSXMemberExpressionObject::IdentifierReference(id) => id.name.to_string(),
        JSXMemberExpressionObject::MemberExpression(m) => {
            format!("{}.{}", jsx_member_obj_name(&m.object), m.property.name)
        }
        JSXMemberExpressionObject::ThisExpression(_) => "this".to_string(),
    }
}

/// One JSX child as the JSX runtime passes it: a node, the text React keeps
/// (a string), or a spread child.
enum JsxChild {
    Node(Expr),
    Text(String),
    Spread(Expr),
}

impl JsxChild {
    /// The child as a host element's children list keeps it: its text is
    /// no node.
    fn node(self) -> Option<Expr> {
        match self {
            JsxChild::Node(e) | JsxChild::Spread(e) => Some(e),
            JsxChild::Text(_) => None,
        }
    }
}

/// `child` lowered, `None` for what React drops: an empty `{}` and text the
/// JSX whitespace rule empties ([`jsx_text`]).
fn lower_jsx_child_value(child: &JSXChild, builder: &mut BlockBuilder) -> Option<JsxChild> {
    match child {
        JSXChild::Element(el) => Some(JsxChild::Node(lower_jsx_element(el, builder))),
        JSXChild::Fragment(frag) => Some(JsxChild::Node(lower_jsx_fragment(frag, builder))),
        JSXChild::ExpressionContainer(ec) => ec
            .expression
            .as_expression()
            .map(|e| JsxChild::Node(lower_expr(e, builder))),
        // `<div>{...items}</div>`: the children are whatever `items` holds.
        // Keeping the source as a child mirrors the array-literal spread.
        JSXChild::Spread(sp) => Some(JsxChild::Spread(lower_expr(&sp.expression, builder))),
        JSXChild::Text(t) => jsx_text(&t.value).map(JsxChild::Text),
    }
}

/// The string a JSX text child is, as the JSX transform cleans it: each line
/// trimmed of the whitespace next to a line break, empty lines dropped, the
/// rest joined by one space; `None` when nothing is left.
fn jsx_text(raw: &str) -> Option<String> {
    let lines: Vec<&str> = raw.split(['\n', '\r']).collect();
    let last_non_empty = lines
        .iter()
        .rposition(|l| l.chars().any(|c| c != ' ' && c != '\t'))
        .unwrap_or(0);
    let mut out = String::new();
    for (i, line) in lines.iter().enumerate() {
        let mut text = *line;
        if i > 0 {
            text = text.trim_start_matches([' ', '\t']);
        }
        if i + 1 < lines.len() {
            text = text.trim_end_matches([' ', '\t']);
        }
        if !text.is_empty() {
            out.push_str(&text.replace('\t', " "));
            if i != last_non_empty {
                out.push(' ');
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

/// A component element's `children` prop from its JSX children (#440): none
/// when it has none, the one child itself, or an array of exactly those
/// children. A spread child leaves the count open: an array of at least the
/// others.
fn children_prop(children: Vec<JsxChild>, builder: &mut BlockBuilder) -> Option<Expr> {
    let spread = children.iter().any(|c| matches!(c, JsxChild::Spread(_)));
    let mut elems: Vec<Expr> = children
        .into_iter()
        .map(|c| match c {
            JsxChild::Node(e) | JsxChild::Spread(e) => e,
            JsxChild::Text(s) => Expr::Lit(Prim::String(s)),
        })
        .collect();
    match (elems.len(), spread) {
        (0, _) => None,
        (1, false) => elems.pop(),
        (n, _) => Some(Expr::ArrayLit {
            id: builder.next_expr_id(),
            arity: if spread {
                Arity::AtLeast(n)
            } else {
                Arity::Exact(n)
            },
            elems,
            spread_at: vec![],
        }),
    }
}

fn lower_jsx_fragment(frag: &JSXFragment, builder: &mut BlockBuilder) -> Expr {
    let id = builder.next_expr_id();
    let children = frag
        .children
        .iter()
        .filter_map(|c| lower_jsx_child_value(c, builder))
        .filter_map(JsxChild::node)
        .collect();
    Expr::NativeElem {
        tag: "Fragment".to_string(),
        props: Box::new(Expr::ObjectLit { id, fields: vec![] }),
        children,
        span: builder.span_at(frag.span.start),
        prop_spans: Vec::new(),
    }
}

// ── Operator mapping ──────────────────────────────────────────────────────────

/// Identifier name of a plain assignment target, or `None` for member/index/
/// pattern targets (which the abstract env does not track as a single cell).
pub(super) fn assign_target_ident(target: &AssignmentTarget) -> Option<String> {
    match target {
        AssignmentTarget::AssignmentTargetIdentifier(id) => Some(id.name.to_string()),
        _ => None,
    }
}

/// Lower a member assignment target (`obj.f = …`, `arr[i] = …`) to its object
/// expression and member key, under any type wrapper (`(obj.f as T) = …`).
/// `None` for identifier/pattern targets.
fn assign_target_member(
    target: &AssignmentTarget,
    builder: &mut BlockBuilder,
) -> Option<(Expr, MemberKey)> {
    if let Some(wrapped) = target
        .as_simple_assignment_target()
        .and_then(type_wrapped_target)
    {
        return lower_member_target_expr(wrapped.get_inner_expression(), builder);
    }
    match target {
        AssignmentTarget::StaticMemberExpression(m) => Some((
            lower_expr(&m.object, builder),
            MemberKey::Field(m.property.name.to_string()),
        )),
        AssignmentTarget::ComputedMemberExpression(m) => {
            let obj = lower_expr(&m.object, builder);
            let idx = lower_expr(&m.expression, builder);
            Some((obj, MemberKey::Index(idx)))
        }
        AssignmentTarget::PrivateFieldExpression(p) => Some((
            lower_expr(&p.object, builder),
            MemberKey::Field(format!("#{}", p.field.name)),
        )),
        _ => None,
    }
}

/// The expression a type wrapper around a write target holds
/// (`(obj.f as T)`, `(obj.f)!`, `<T>obj.f`).
pub(super) fn type_wrapped_target<'a, 'b>(
    target: &'b SimpleAssignmentTarget<'a>,
) -> Option<&'b Expression<'a>> {
    match target {
        SimpleAssignmentTarget::TSAsExpression(t) => Some(&t.expression),
        SimpleAssignmentTarget::TSSatisfiesExpression(t) => Some(&t.expression),
        SimpleAssignmentTarget::TSNonNullExpression(t) => Some(&t.expression),
        SimpleAssignmentTarget::TSTypeAssertion(t) => Some(&t.expression),
        _ => None,
    }
}

/// Like [`assign_target_member`] but for a member *expression* in write
/// position (`delete obj.f`).
fn lower_member_target_expr(
    expr: &Expression,
    builder: &mut BlockBuilder,
) -> Option<(Expr, MemberKey)> {
    match expr {
        Expression::StaticMemberExpression(m) => Some((
            lower_expr(&m.object, builder),
            MemberKey::Field(m.property.name.to_string()),
        )),
        Expression::ComputedMemberExpression(m) => {
            let obj = lower_expr(&m.object, builder);
            let idx = lower_expr(&m.expression, builder);
            Some((obj, MemberKey::Index(idx)))
        }
        Expression::PrivateFieldExpression(p) => Some((
            lower_expr(&p.object, builder),
            MemberKey::Field(format!("#{}", p.field.name)),
        )),
        _ => None,
    }
}

/// Lower an assignment *target* to the writes it performs, recursing through
/// destructuring patterns. The mirror of `lower_binding_pattern`, but emitting
/// `Stmt::Assign` (rebinding an existing cell) instead of `Stmt::Let`.
///
/// Every leaf identifier is written on every path: a shape the walker cannot
/// track precisely passes `opaque()` down rather than emitting nothing, because
/// leaving a variable at its previous abstract value falsifies it.
pub(super) fn lower_assignment_target(
    target: &AssignmentTarget,
    rhs: Expr,
    span: Option<SourceRange>,
    builder: &mut BlockBuilder,
) {
    match target {
        AssignmentTarget::AssignmentTargetIdentifier(id) => {
            builder.push_stmt(Stmt::Assign {
                var: id.name.to_string(),
                rhs,
                span,
            });
        }
        AssignmentTarget::ArrayAssignmentTarget(arr) => {
            let temp = format!("__dstr_{}", arr.span.start);
            builder.push_stmt(Stmt::Let {
                var: temp.clone(),
                rhs,
                span,
            });
            builder.push_stmt(super::cfg_builder::iterate(&temp, span));
            for (i, elem) in arr.elements.iter().enumerate() {
                let Some(elem) = elem else { continue };
                let elem_rhs = Expr::IndexAccess {
                    arr: Box::new(Expr::Var(temp.clone())),
                    idx: Box::new(Expr::Lit(Prim::Int(i as i32))),
                };
                lower_assignment_maybe_default(elem, elem_rhs, builder);
            }
            // `[a, ...rest] = xs`: `rest` is a new array of the remaining
            // entries ([`rest_copy`]), as in `lower_binding_pattern`.
            if let Some(rest) = &arr.rest {
                let copy = rest_copy(Expr::Var(temp.clone()), true, builder);
                lower_assignment_target(&rest.target, copy, None, builder);
            }
            let binds_names = arr.elements.iter().flatten().all(|e| {
                matches!(
                    e,
                    AssignmentTargetMaybeDefault::AssignmentTargetIdentifier(_)
                )
            });
            if !binds_names {
                builder.push_stmt(super::cfg_builder::iterate(&temp, span));
            }
        }
        AssignmentTarget::ObjectAssignmentTarget(obj) => {
            let temp = format!("__dstr_{}", obj.span.start);
            builder.push_stmt(Stmt::Let {
                var: temp.clone(),
                rhs,
                span,
            });
            for prop in &obj.properties {
                match prop {
                    // `({ a = fallback } = o)`: `a` holds `o.a`, replaced
                    // by the fallback when that is `undefined` (#256).
                    AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(p) => {
                        let p_span = builder.span_at(p.span.start);
                        let name = p.binding.name.to_string();
                        builder.push_stmt(Stmt::Assign {
                            var: name.clone(),
                            rhs: Expr::FieldAccess {
                                obj: Box::new(Expr::Var(temp.clone())),
                                field: name.clone(),
                            },
                            span: p_span,
                        });
                        if let Some(init) = &p.init {
                            lower_default(&name, init, true, builder);
                        }
                    }
                    AssignmentTargetProperty::AssignmentTargetPropertyProperty(p) => {
                        let obj = Box::new(Expr::Var(temp.clone()));
                        let prop_rhs = match property_name(&p.name) {
                            Some(field) => Expr::FieldAccess { obj, field },
                            // Computed key: the target gets `o[k]`, the
                            // member `k` names when its value names one.
                            None => match p.name.as_expression() {
                                Some(e) => Expr::IndexAccess {
                                    arr: obj,
                                    idx: Box::new(lower_expr(e, builder)),
                                },
                                None => opaque(),
                            },
                        };
                        lower_assignment_maybe_default(&p.binding, prop_rhs, builder);
                    }
                }
            }
            if let Some(rest) = &obj.rest {
                let copy = rest_copy(Expr::Var(temp.clone()), false, builder);
                lower_assignment_target(&rest.target, copy, None, builder);
            }
        }
        // Member targets nested in a pattern (`[obj.f] = xs`).
        _ => match assign_target_member(target, builder) {
            Some((obj, key)) => builder.push_stmt(Stmt::MemberWrite {
                id: builder.next_call_id(),
                obj,
                key,
                rhs,
                span,
            }),
            // A TS-wrapped or otherwise unrecognised target. Emitting the RHS
            // keeps its reads; the cell it writes is untracked either way.
            None => builder.push_stmt(Stmt::ExprStmt(rhs, span)),
        },
    }
}

/// An array element or object property target, which may carry a default
/// (`[a = 1] = xs`): the source is read into a temp, which the default
/// replaces when it is `undefined`, and the target gets the temp (#256).
fn lower_assignment_maybe_default(
    target: &AssignmentTargetMaybeDefault,
    rhs: Expr,
    builder: &mut BlockBuilder,
) {
    match target {
        AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(d) => {
            let temp = format!("__dflt_{}", d.span.start);
            builder.push_stmt(Stmt::Let {
                var: temp.clone(),
                rhs,
                span: None,
            });
            lower_default(&temp, &d.init, true, builder);
            lower_assignment_target(&d.binding, Expr::Var(temp), None, builder);
        }
        other => match other.as_assignment_target() {
            Some(t) => lower_assignment_target(t, rhs, None, builder),
            None => builder.push_stmt(Stmt::ExprStmt(rhs, None)),
        },
    }
}

/// `a ??= v`, `a ||= v`, `a &&= v` on a name or a member: a short-circuit
/// whose right arm evaluates `v` and writes it, the diamond [`lower_logical`]
/// builds, and the target read back as the value. `ref.current ??= new Map()`
/// writes only while `ref.current` is nullish, which is what makes it a lazy
/// init (#228); writing `v` on every path was a write the program does not
/// make. A member target's object and a computed key are read once: anything
/// but a call-free path is bound to a temp first.
fn lower_logical_assignment(assign: &AssignmentExpression, builder: &mut BlockBuilder) -> Expr {
    let span = builder.span_at(assign.span.start);
    let once = |e: Expr, at: oxc_span::Span, builder: &mut BlockBuilder| {
        if crate::ir::free_vars::call_free_key(&e).is_some() {
            return e;
        }
        let tmp = builder.fresh_temp(at);
        builder.push_stmt(Stmt::Let {
            var: tmp.clone(),
            rhs: e,
            span,
        });
        Expr::Var(tmp)
    };
    let name = assign_target_ident(&assign.left);
    // The source of the target's object and computed key, which name their
    // temps.
    let (obj_at, key_at) = match &assign.left {
        AssignmentTarget::ComputedMemberExpression(m) => (m.object.span(), m.expression.span()),
        other => match other.as_member_expression() {
            Some(m) => (m.object().span(), other.span()),
            None => (other.span(), other.span()),
        },
    };
    let member = match name {
        Some(_) => None,
        None => assign_target_member(&assign.left, builder).map(|(obj, key)| {
            let obj = once(obj, obj_at, builder);
            let key = match key {
                MemberKey::Index(i) => MemberKey::Index(once(i, key_at, builder)),
                field => field,
            };
            (obj, key)
        }),
    };
    let read = match (&name, &member) {
        (Some(name), _) => Expr::Var(name.clone()),
        (None, Some((obj, MemberKey::Field(f)))) => Expr::FieldAccess {
            obj: Box::new(obj.clone()),
            field: f.clone(),
        },
        (None, Some((obj, MemberKey::Index(i)))) => Expr::IndexAccess {
            arr: Box::new(obj.clone()),
            idx: Box::new(i.clone()),
        },
        (None, None) => opaque(),
    };
    let rhs_id = builder.new_block();
    let join_id = builder.new_block();
    let (cond, then_, else_) = match assign.operator.to_logical_operator() {
        Some(LogicalOperator::And) => (read.clone(), rhs_id, join_id),
        Some(LogicalOperator::Or) => (read.clone(), join_id, rhs_id),
        _ => (nullish_test(read.clone()), rhs_id, join_id),
    };
    let bid = builder.seal_with(Terminator::Branch {
        cond,
        then_,
        else_,
        span,
        chain_link: false,
    });
    builder.add_edge(bid, then_, EdgeKind::IfTrue);
    builder.add_edge(bid, else_, EdgeKind::IfFalse);

    builder.start_block(rhs_id);
    let value = lower_expr(&assign.right, builder);
    builder.push_stmt(match (name, member) {
        (Some(var), _) => Stmt::Assign {
            var,
            rhs: value,
            span,
        },
        (None, Some((obj, key))) => Stmt::MemberWrite {
            id: builder.next_call_id(),
            obj,
            key,
            rhs: value,
            span,
        },
        (None, None) => Stmt::ExprStmt(value, span),
    });
    let r = builder.seal_with(Terminator::Jump(join_id));
    builder.add_edge(r, join_id, EdgeKind::Unconditional);

    builder.start_block(join_id);
    read
}

/// `IrBinOp` for a compound-assignment operator: `x op= e` lowers to
/// `x = x op e`. Returns `None` for `=` and for the logical compounds
/// (`&&=`, `||=`, `??=`), which are short-circuits, not binary operators.
fn faithful_compound_binop(op: AssignmentOperator) -> Option<IrBinOp> {
    match op {
        AssignmentOperator::Addition => Some(IrBinOp::Add),
        AssignmentOperator::Subtraction => Some(IrBinOp::Sub),
        AssignmentOperator::Multiplication => Some(IrBinOp::Mul),
        AssignmentOperator::Division => Some(IrBinOp::Div),
        AssignmentOperator::Remainder => Some(IrBinOp::Mod),
        AssignmentOperator::Exponential => Some(IrBinOp::Pow),
        // Faithful since the bitwise operators became real `IrBinOp` variants:
        // `x &= mask` is now `x = x & mask` rather than a havoc to ⊤.
        AssignmentOperator::BitwiseAnd => Some(IrBinOp::BitAnd),
        AssignmentOperator::BitwiseOR => Some(IrBinOp::BitOr),
        AssignmentOperator::BitwiseXOR => Some(IrBinOp::BitXor),
        AssignmentOperator::ShiftLeft => Some(IrBinOp::Shl),
        AssignmentOperator::ShiftRight => Some(IrBinOp::Shr),
        AssignmentOperator::ShiftRightZeroFill => Some(IrBinOp::UShr),
        _ => None,
    }
}

/// `e == null`, the test JavaScript makes for `??`, `??=` and an optional
/// link: loose, so it holds for `undefined` too, and its false side holds
/// neither (#303).
fn nullish_test(e: Expr) -> Expr {
    Expr::BinOp {
        op: IrBinOp::LooseEq,
        lhs: Box::new(e),
        rhs: Box::new(Expr::Lit(Prim::Null)),
    }
}

fn lower_binop(op: BinaryOperator) -> IrBinOp {
    match op {
        BinaryOperator::Addition => IrBinOp::Add,
        BinaryOperator::Subtraction => IrBinOp::Sub,
        BinaryOperator::Multiplication => IrBinOp::Mul,
        BinaryOperator::Division => IrBinOp::Div,
        BinaryOperator::StrictEquality => IrBinOp::Eq,
        BinaryOperator::StrictInequality => IrBinOp::Neq,
        BinaryOperator::Equality => IrBinOp::LooseEq,
        BinaryOperator::Inequality => IrBinOp::LooseNeq,
        BinaryOperator::LessThan => IrBinOp::Lt,
        BinaryOperator::GreaterThan => IrBinOp::Gt,
        BinaryOperator::LessEqualThan => IrBinOp::Leq,
        BinaryOperator::GreaterEqualThan => IrBinOp::Geq,
        BinaryOperator::Remainder => IrBinOp::Mod,
        BinaryOperator::Exponential => IrBinOp::Pow,
        BinaryOperator::In => IrBinOp::In,
        BinaryOperator::Instanceof => IrBinOp::InstanceOf,
        // Bitwise/shift: modelled as themselves so `eval_binop` can use the
        // int32/uint32 range they guarantee.
        BinaryOperator::BitwiseAnd => IrBinOp::BitAnd,
        BinaryOperator::BitwiseOR => IrBinOp::BitOr,
        BinaryOperator::BitwiseXOR => IrBinOp::BitXor,
        BinaryOperator::ShiftLeft => IrBinOp::Shl,
        BinaryOperator::ShiftRight => IrBinOp::Shr,
        BinaryOperator::ShiftRightZeroFill => IrBinOp::UShr,
        // No wildcard: every operator says what is known about it, and a new
        // one added to the language must be given a variant here, not fall
        // through to an opaque one.
    }
}

// ── Shared helpers (used by cfg_builder.rs too) ───────────────────────────────

pub(super) fn empty_cfg() -> CFG {
    let mut blocks = std::collections::BTreeMap::new();
    blocks.insert(
        0,
        BasicBlock {
            id: 0,
            stmts: vec![],
            term: Terminator::Unreachable,
        },
    );
    CFG {
        entry: 0,
        blocks,
        edges: vec![],
        constructs: true,
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::cfg::EdgeKind;
    use crate::ir::free_vars::compute_free_vars;
    use crate::lowering::cfg_builder::build_cfg;
    use oxc_allocator::Allocator;
    use oxc_ast::ast::Statement;
    use oxc_parser::{ParseOptions, Parser};
    use oxc_span::SourceType;

    fn build(src: &str) -> CFG {
        let alloc = Allocator::default();
        let ret = Parser::new(&alloc, src, SourceType::tsx())
            .with_options(ParseOptions::default())
            .parse();
        assert!(
            ret.diagnostics.is_empty(),
            "parse errors: {:?}",
            ret.diagnostics
        );
        let func = ret.program.body.iter().find_map(|s| match s {
            Statement::FunctionDeclaration(f) => f
                .body
                .as_ref()
                .map(|b| build_cfg(b, &crate::lowering::LowerCtx::empty())),
            _ => None,
        });
        func.expect("no function found")
    }

    #[test]
    fn nested_callee_calls_bind_distinct_temps() {
        // `get()` and `get()()` start at the same offset: one temp each, or
        // the second `Let` rebinds the first's name to a call of itself.
        let cfg = build("function f() { get()()(1); }");
        let temps: Vec<&str> = cfg
            .blocks
            .values()
            .flat_map(|b| &b.stmts)
            .filter_map(|s| match s {
                Stmt::Let { var, .. } if var.starts_with("__call_") => Some(var.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(temps.len(), 2, "{temps:?}");
        assert_ne!(temps[0], temps[1]);
    }

    /// A tag is called with the strings array first, then each `${…}`
    /// value (#296).
    #[test]
    fn a_tagged_template_hands_its_tag_the_strings_first() {
        let cfg = build("function f(a) { tag`x${a}y${1}`; }");
        let args = cfg
            .blocks
            .values()
            .flat_map(|b| &b.stmts)
            .find_map(|s| match s {
                Stmt::Let {
                    rhs: Expr::Call { args, .. },
                    ..
                }
                | Stmt::ExprStmt(Expr::Call { args, .. }, _) => Some(args.clone()),
                _ => None,
            })
            .expect("the tag's call");
        assert_eq!(args.len(), 3, "{args:?}");
        assert!(matches!(args[0], Expr::SummaryVal(SummaryValue::Top)));
        assert!(matches!(&args[1], Expr::Var(v) if v == "a"), "{args:?}");
        assert!(matches!(args[2], Expr::Lit(Prim::Int(1))), "{args:?}");
    }

    #[test]
    fn ternary_splits_three_blocks() {
        // const x = cond ? a : b; return x;
        let cfg = build("function f(cond, a, b) { const x = cond ? a : b; return x; }");
        // entry(Branch) + then(Let tmp=a, Jump) + else(Let tmp=b, Jump) + join(Let x=tmp, Return)
        assert!(
            cfg.blocks.len() >= 4,
            "expected ≥4 blocks, got {}",
            cfg.blocks.len()
        );
        let if_true = cfg
            .edges
            .iter()
            .filter(|e| matches!(e.kind, EdgeKind::IfTrue))
            .count();
        let if_false = cfg
            .edges
            .iter()
            .filter(|e| matches!(e.kind, EdgeKind::IfFalse))
            .count();
        assert_eq!(if_true, 1);
        assert_eq!(if_false, 1);
    }

    #[test]
    fn logical_and_splits_blocks() {
        // enabled && doSomething() the call must be inside a conditional block
        let cfg = build("function f(enabled) { enabled && doSomething(); }");
        // entry: Let __t0=enabled, Branch(Var(__t0), rhs, join)
        // rhs: Assign __t0 = doSomething(), Jump(join)
        // join: ExprStmt(Var(__t0)) [pushed by ExprStmt handler] + Unreachable
        assert!(
            cfg.blocks.len() >= 3,
            "expected ≥3 blocks, got {}",
            cfg.blocks.len()
        );
        let branches: Vec<_> = cfg
            .blocks
            .values()
            .filter(|b| matches!(b.term, crate::ir::cfg::Terminator::Branch { .. }))
            .collect();
        assert_eq!(branches.len(), 1, "expected 1 branch block");
    }

    #[test]
    fn logical_or_splits_blocks() {
        let cfg = build("function f(a, b) { return a || b; }");
        assert!(cfg.blocks.len() >= 3);
        let back_edges = cfg
            .edges
            .iter()
            .filter(|e| matches!(e.kind, EdgeKind::Back))
            .count();
        assert_eq!(back_edges, 0); // no loops
    }

    #[test]
    fn nested_ternary() {
        let cfg = build("function f(a, b, c) { return a ? b : c ? 1 : 0; }");
        // outer ternary + inner ternary = 2 branches
        let branches = cfg
            .blocks
            .values()
            .filter(|b| matches!(b.term, crate::ir::cfg::Terminator::Branch { .. }))
            .count();
        assert!(
            branches >= 2,
            "expected ≥2 branches for nested ternary, got {branches}"
        );
    }

    #[test]
    fn concise_arrow_body_returns_its_expression() {
        // A concise-body arrow (`c => c + 1`) must lower its implicit return into a
        // `Return` terminator carrying the expression; otherwise the body evaluates
        // to Bottom and functional-updater infinite loops (`setCount(c => c + 1)`)
        // go undetected.
        let cfg = build("function f() { const cb = (c) => c + 1; return cb; }");
        let entry = cfg.blocks.get(&cfg.entry).unwrap();
        let body = match entry.stmts.first() {
            Some(Stmt::Let {
                rhs: Expr::FnLit { body_cfg, .. },
                ..
            }) => body_cfg,
            other => panic!("expected `const cb = FnLit`, got {other:?}"),
        };
        let body_entry = body.blocks.get(&body.entry).expect("body entry block");
        assert!(
            matches!(body_entry.term, Terminator::Return(Expr::BinOp { .. }, _)),
            "concise arrow body must Return its expression, got {:?}",
            body_entry.term
        );
    }

    #[test]
    fn jsx_no_panic() {
        build("function App() { return <div className=\"foo\"><span>{x}</span></div>; }");
    }

    #[test]
    fn arrow_fn_gets_sub_cfg() {
        let cfg = build("function f() { const cb = () => 42; return cb; }");
        let entry = cfg.blocks.get(&cfg.entry).unwrap();
        // First stmt should be Let { var: "cb", rhs: FnLit { ... } }
        assert!(
            matches!(
                entry.stmts.first(),
                Some(crate::ir::stmt::Stmt::Let {
                    rhs: Expr::FnLit { .. },
                    ..
                })
            ),
            "expected FnLit for arrow function"
        );
    }

    #[test]
    fn coalesce_splits_blocks() {
        let cfg = build("function f(a, b) { return a ?? b; }");
        assert!(cfg.blocks.len() >= 3);
    }

    /// `a ?? b` evaluates `b` when `a` is nullish, so it branches on
    /// `t == null` with the rhs on the true side — never on `t`'s truthiness,
    /// which would drop `0`, `""` and `false` from the kept side.
    #[test]
    fn coalesce_branches_on_nullishness() {
        let cfg = build("function f(a, b) { return a ?? b; }");
        let entry = cfg.blocks.get(&cfg.entry).unwrap();
        let Terminator::Branch { cond, then_, .. } = &entry.term else {
            panic!("expected a branch, got {:?}", entry.term);
        };
        assert!(
            matches!(cond, Expr::BinOp { op: IrBinOp::LooseEq, rhs, .. }
                if matches!(rhs.as_ref(), Expr::Lit(Prim::Null))),
            "expected `t == null`, got {cond:?}"
        );
        let rhs_block = cfg.blocks.get(then_).unwrap();
        assert!(
            matches!(rhs_block.stmts.first(), Some(Stmt::Assign { .. })),
            "the true side evaluates the rhs"
        );
        let true_edge = cfg
            .edges
            .iter()
            .find(|e| e.from == cfg.entry && e.to == *then_)
            .unwrap();
        assert_eq!(true_edge.kind, EdgeKind::IfTrue);
    }

    /// All `Stmt::Assign { var, rhs }` in `cfg`'s entry block, for assertions.
    fn entry_assigns(cfg: &CFG) -> Vec<(String, Expr)> {
        cfg.blocks
            .get(&cfg.entry)
            .unwrap()
            .stmts
            .iter()
            .filter_map(|s| match s {
                Stmt::Assign { var, rhs, .. } => Some((var.clone(), rhs.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn reassignment_emits_assign() {
        // `i = i + 1` must write back to `i` via a `Stmt::Assign`.
        let cfg = build("function f() { let i = 0; i = i + 1; }");
        let assigns = entry_assigns(&cfg);
        assert!(
            assigns.iter().any(|(v, rhs)| v == "i"
                && matches!(
                    rhs,
                    Expr::BinOp {
                        op: IrBinOp::Add,
                        ..
                    }
                )),
            "expected `Assign i = i + 1`, got {assigns:?}"
        );
    }

    #[test]
    fn compound_assignment_reconstructs_binop() {
        // `s += 2` → `s = s + 2`.
        let cfg = build("function f() { let s = 0; s += 2; }");
        let assigns = entry_assigns(&cfg);
        let (_, rhs) = assigns
            .iter()
            .find(|(v, _)| v == "s")
            .expect("expected Assign for s");
        match rhs {
            Expr::BinOp { op, lhs, .. } => {
                assert!(matches!(op, IrBinOp::Add));
                assert!(matches!(lhs.as_ref(), Expr::Var(v) if v == "s"));
            }
            other => panic!("expected `s + 2`, got {other:?}"),
        }
    }

    #[test]
    fn update_expression_emits_increment() {
        // `i++` → `i = i + 1`.
        let cfg = build("function f() { let i = 0; i++; }");
        let assigns = entry_assigns(&cfg);
        assert!(
            assigns.iter().any(|(v, rhs)| v == "i"
                && matches!(
                    rhs,
                    Expr::BinOp {
                        op: IrBinOp::Add,
                        ..
                    }
                )),
            "expected `Assign i = i + 1` from i++, got {assigns:?}"
        );
    }

    #[test]
    fn decrement_emits_sub() {
        let cfg = build("function f() { let i = 0; i--; }");
        let assigns = entry_assigns(&cfg);
        assert!(
            assigns.iter().any(|(v, rhs)| v == "i"
                && matches!(
                    rhs,
                    Expr::BinOp {
                        op: IrBinOp::Sub,
                        ..
                    }
                )),
            "expected `Assign i = i - 1` from i--, got {assigns:?}"
        );
    }

    /// `"a"++` is no concatenation: the operand is converted to a number first,
    /// and the value is the converted old one (postfix) or the new one (#523).
    #[test]
    fn an_update_converts_its_operand_and_yields_the_converted_value() {
        let cfg = build("function f() { let i: any = 'a'; const a = i++; const b = ++i; }");
        let stmts = &cfg.blocks[&cfg.entry].stmts;
        let bound = |name: &str| {
            stmts.iter().find_map(|s| match s {
                Stmt::Let { var, rhs, .. } if var == name => Some(rhs.clone()),
                _ => None,
            })
        };
        let temp_of = |name: &str| match bound(name) {
            Some(Expr::Var(t)) => t,
            other => panic!("`{name}` is bound to {other:?}"),
        };
        let plus_i = |e: &Expr| {
            matches!(e, Expr::UnaryOp { op: IrUnaryOp::Plus, arg }
                if matches!(&**arg, Expr::Var(v) if v == "i"))
        };
        let plus_one = |e: &Expr, lhs: &dyn Fn(&Expr) -> bool| {
            matches!(e, Expr::BinOp { op: IrBinOp::Add, lhs: l, rhs: r }
                if lhs(l) && matches!(&**r, Expr::Lit(Prim::Int(1))))
        };
        let writes: Vec<Expr> = entry_assigns(&cfg)
            .into_iter()
            .filter(|(v, _)| v == "i")
            .map(|(_, rhs)| rhs)
            .collect();
        let (old, new) = (temp_of("a"), temp_of("b"));
        assert!(plus_i(&bound(&old).unwrap()), "{stmts:?}");
        assert!(
            plus_one(&writes[0], &|e| matches!(e, Expr::Var(v) if *v == old)),
            "{writes:?}"
        );
        assert!(plus_one(&bound(&new).unwrap(), &plus_i), "{stmts:?}");
        let reads_new = matches!(&writes[1], Expr::Var(v) if *v == new);
        assert!(reads_new, "{writes:?}");
    }

    #[test]
    fn logical_compound_assignment_writes_on_its_short_circuit_arm() {
        // `x ||= 3` is a short-circuit, not a binary operator: the write runs
        // on the falsy arm of a branch on `x`, never on every path, and is
        // never aliased onto `Add` (#228).
        let cfg = build("function f() { let x = 9; x ||= 3; }");
        assert!(
            entry_assigns(&cfg).iter().all(|(v, _)| v != "x"),
            "the write is not on every path"
        );
        let Terminator::Branch { cond, else_, .. } = &cfg.blocks[&cfg.entry].term else {
            panic!("expected a branch on `x`");
        };
        assert!(matches!(cond, Expr::Var(v) if v == "x"), "{cond:?}");
        assert!(
            cfg.blocks[else_].stmts.iter().any(|s| matches!(s,
                Stmt::Assign { var, rhs: Expr::Lit(Prim::Int(3)), .. } if var == "x")),
            "the falsy arm writes 3"
        );
    }

    /// `x &= mask` used to havoc `x` to ⊤ only because `lower_binop` had no
    /// faithful op for `&`. It has one now, so the compound is exact.
    #[test]
    fn bitwise_compound_assignment_is_faithful() {
        let cfg = build("function f() { let x = 9; x &= 3; }");
        let assigns = entry_assigns(&cfg);
        let (_, rhs) = assigns
            .iter()
            .find(|(v, _)| v == "x")
            .expect("expected Assign for x");
        assert!(
            matches!(
                rhs,
                Expr::BinOp {
                    op: IrBinOp::BitAnd,
                    ..
                }
            ),
            "`x &= 3` must lower to `x = x & 3`, got {rhs:?}"
        );
    }

    /// `x %= k` and `x **= k` were havocs to ⊤ while `%` and `**` had no
    /// `IrBinOp`. They have one now, so the compounds are exact too.
    #[test]
    fn mod_and_pow_compound_assignments_are_faithful() {
        for (source, expected) in [
            ("function f() { let x = 9; x %= 4; }", IrBinOp::Mod),
            ("function f() { let x = 9; x **= 2; }", IrBinOp::Pow),
        ] {
            let cfg = build(source);
            let assigns = entry_assigns(&cfg);
            let (_, rhs) = assigns
                .iter()
                .find(|(v, _)| v == "x")
                .expect("expected Assign for x");
            let Expr::BinOp { op, .. } = rhs else {
                panic!("{source} must lower to a BinOp assignment, got {rhs:?}");
            };
            assert_eq!(
                std::mem::discriminant(op),
                std::mem::discriminant(&expected),
                "{source} lowered to {op:?}"
            );
        }
    }

    /// Every operator keeps its identity through lowering. Folded into one
    /// opaque variant they were sound but told the domain nothing — `%` lost
    /// its range, `in` lost the fact that it is a boolean — and, before that,
    /// `%` was even aliased onto `Add`.
    #[test]
    fn binary_operators_keep_their_identity() {
        for (source, expected) in [
            ("function f(n) { return n % 2; }", IrBinOp::Mod),
            ("function f(n) { return n ** 2; }", IrBinOp::Pow),
            ("function f(n) { return 'k' in n; }", IrBinOp::In),
            (
                "function f(n) { return n instanceof Date; }",
                IrBinOp::InstanceOf,
            ),
            ("function f(n) { return n & 3; }", IrBinOp::BitAnd),
            ("function f(n) { return n | 3; }", IrBinOp::BitOr),
            ("function f(n) { return n ^ 3; }", IrBinOp::BitXor),
            ("function f(n) { return n << 3; }", IrBinOp::Shl),
            ("function f(n) { return n >> 3; }", IrBinOp::Shr),
            ("function f(n) { return n >>> 3; }", IrBinOp::UShr),
        ] {
            let cfg = build(source);
            let body = cfg.blocks.get(&0).expect("expected entry block");
            let Terminator::Return(Expr::BinOp { op, .. }, _) = &body.term else {
                panic!("expected a BinOp return for {source}, got {:?}", body.term);
            };
            assert_eq!(
                std::mem::discriminant(op),
                std::mem::discriminant(&expected),
                "{source} lowered to {op:?}"
            );
        }
    }

    #[test]
    fn unary_coercions_are_not_the_identity() {
        // `~n`, `typeof n`, `+n` are coercions. Returning the operand aliased
        // them onto the identity, so `~5` evaluated to `5` instead of `-6` —
        // the `BinOp::Add` defect, unary. Each now keeps its own operator, so
        // the domain can compute the coercion instead of widening to ⊤.
        for (source, expected) in [
            ("function f(n) { return ~n; }", IrUnaryOp::BitNot),
            ("function f(n) { return typeof n; }", IrUnaryOp::TypeOf),
            ("function f(n) { return +n; }", IrUnaryOp::Plus),
        ] {
            let cfg = build(source);
            let body = cfg.blocks.get(&0).expect("expected entry block");
            let Terminator::Return(Expr::UnaryOp { op, .. }, _) = &body.term else {
                panic!(
                    "expected a UnaryOp return for {source}, got {:?}",
                    body.term
                );
            };
            assert_eq!(
                std::mem::discriminant(op),
                std::mem::discriminant(&expected),
                "{source} lowered to {op:?}"
            );
        }
    }

    #[test]
    fn void_is_undefined_and_keeps_its_operand() {
        // `void e` is always `undefined`, but `e` still runs.
        let cfg = build("function f(n) { return void g(n); }");
        let body = cfg.blocks.get(&0).expect("expected entry block");
        assert!(
            matches!(body.term, Terminator::Return(Expr::Lit(Prim::Unit), _)),
            "void must evaluate to undefined, got {:?}",
            body.term
        );
        assert!(
            compute_free_vars(&cfg).contains("n"),
            "void must not swallow its operand's reads"
        );
    }

    #[test]
    fn destructuring_assignment_writes_every_target() {
        // Dropping the write left `a` and `b` at their previous abstract
        // values — a stale binding is an assertion, not ignorance.
        let cfg = build("function f(xs) { let a = 1, b = 2; [a, b] = xs; }");
        let written: Vec<String> = entry_assigns(&cfg).into_iter().map(|(v, _)| v).collect();
        for var in ["a", "b"] {
            assert!(
                written.iter().any(|v| v == var),
                "`{var}` must be reassigned by the destructuring, got {written:?}"
            );
        }
    }

    #[test]
    fn object_destructuring_assignment_writes_every_target() {
        let cfg = build("function f(o) { let a = 1, rest = 2; ({ a, ...rest } = o); }");
        let written: Vec<String> = entry_assigns(&cfg).into_iter().map(|(v, _)| v).collect();
        for var in ["a", "rest"] {
            assert!(
                written.iter().any(|v| v == var),
                "`{var}` must be reassigned by the destructuring, got {written:?}"
            );
        }
    }

    #[test]
    fn spreads_and_computed_keys_keep_their_reads() {
        // Every one of these dropped the read of `opts`, which the deps rules
        // consume as "`opts` is not used" — a claim, not an over-approximation.
        for source in [
            "function f(opts) { g({ ...opts }); }",
            "function f(opts) { g([...opts]); }",
            "function f(opts) { g(...opts); }",
            "function f(opts) { g({ [opts]: 1 }); }",
            "function f(opts) { new C(...opts); }",
            "function f(opts, o) { const { a = opts } = o; }",
            "function f(opts) { g(<div title={<>{opts}</>} />); }",
            "function f(opts) { g(<div>{...opts}</div>); }",
        ] {
            assert!(
                compute_free_vars(&build(source)).contains("opts"),
                "read of `opts` must survive lowering: {source}"
            );
        }
    }

    /// #370: a computed key of a literal, an accessor or a class member is
    /// converted where it is evaluated, a statement the converting positions
    /// read ([`Expr::conversions`]).
    #[test]
    fn a_computed_key_converts_where_it_is_evaluated() {
        for source in [
            "function f(k) { g({ [k]: 1 }); }",
            "function f(k) { g({ get [k]() { return 1; } }); }",
            "function f(k) { class C { [k]() {} } g(C); }",
            "function f(k) { class C { [k] = 1; } g(C); }",
        ] {
            let cfg = build(source);
            let converted = cfg.blocks.values().flat_map(|b| &b.stmts).any(|s| {
                matches!(
                    s,
                    Stmt::ExprStmt(Expr::UnaryOp { op: IrUnaryOp::ToKey, arg }, _)
                        if matches!(arg.as_ref(), Expr::Var(v) if v == "k")
                )
            });
            assert!(converted, "the key `k` must convert: {source}");
        }
    }

    // ── Optional chains (#301) ────────────────────────────────────────────────

    /// How many calls of `name` (the callee's root variable) `block` holds,
    /// at any depth of its expressions.
    fn calls_of(block: &BasicBlock, name: &str) -> usize {
        fn root(e: &Expr) -> Option<&str> {
            match e.peel_ts() {
                Expr::Var(v) => Some(v),
                Expr::FieldAccess { obj, .. } => root(obj),
                Expr::IndexAccess { arr, .. } => root(arr),
                _ => None,
            }
        }
        fn walk(e: &Expr, name: &str, n: &mut usize) {
            if let Expr::Call { fn_, .. } = e
                && root(fn_) == Some(name)
            {
                *n += 1;
            }
            e.for_each_child(&mut |c| walk(c, name, n));
        }
        let mut n = 0;
        block.for_each_expr(&mut |e| walk(e, name, &mut n));
        n
    }

    /// Every `Branch` of `cfg`: (block, condition, then, else).
    fn branches(cfg: &CFG) -> Vec<(BlockId, &Expr, BlockId, BlockId)> {
        cfg.blocks
            .values()
            .filter_map(|b| match &b.term {
                Terminator::Branch {
                    cond, then_, else_, ..
                } => Some((b.id, cond, *then_, *else_)),
                _ => None,
            })
            .collect()
    }

    /// `cond` is `<tested> == null`, with `tested` spelled as `key`.
    fn tests_nullish(cond: &Expr, key: &str) -> bool {
        matches!(cond, Expr::BinOp { op: IrBinOp::LooseEq, lhs, rhs }
            if matches!(rhs.as_ref(), Expr::Lit(Prim::Null))
                && crate::ir::free_vars::call_free_key(lhs).as_deref() == Some(key))
    }

    /// `cb?.(x())`: the arguments run only when `cb` is not nullish, so the
    /// call and its arguments sit on the false side of `cb == null`, and the
    /// statement keeps the shape of `cb(x());` there.
    #[test]
    fn an_optional_calls_arguments_sit_behind_a_nullish_test() {
        let cfg = build("function f(cb) { cb?.(x()); }");
        let bs = branches(&cfg);
        let [(at, cond, exit, rest)] = bs[..] else {
            panic!("one branch expected: {:?}", cfg.blocks);
        };
        assert_eq!(at, cfg.entry);
        assert!(tests_nullish(cond, "cb"), "{cond:?}");
        let rest_block = &cfg.blocks[&rest];
        assert!(
            matches!(rest_block.stmts.first(), Some(Stmt::ExprStmt(Expr::Call { fn_, args, .. }, _))
                if matches!(fn_.as_ref(), Expr::Var(v) if v == "cb")
                    && matches!(args.as_slice(), [Expr::Call { .. }])),
            "{rest_block:?}"
        );
        assert_eq!(calls_of(&cfg.blocks[&cfg.entry], "x"), 0);
        assert_eq!(calls_of(&cfg.blocks[&exit], "x"), 0);
        let kind = |to| {
            cfg.edges
                .iter()
                .find(|e| e.from == at && e.to == to)
                .map(|e| e.kind.clone())
        };
        assert_eq!(kind(exit), Some(EdgeKind::IfTrue));
        assert_eq!(kind(rest), Some(EdgeKind::IfFalse));
    }

    /// JavaScript skips the whole rest of the chain at the first nullish
    /// link: the member call after `a?.b`, a computed index, a call whose
    /// value is read on.
    #[test]
    fn the_rest_of_a_chain_sits_behind_its_first_optional_link() {
        for (src, tested, callee) in [
            ("function f(a) { a?.b.c(x()); }", "a", "x"),
            ("function f(a) { return a?.[i()]; }", "a", "i"),
            ("function f(g) { return g?.(1).y; }", "g", "g"),
            ("function f(g) { g?.(1).y(); }", "g", "g"),
        ] {
            let cfg = build(src);
            let (at, cond, exit, _) = branches(&cfg)[0];
            assert_eq!(at, cfg.entry, "{src}");
            assert!(tests_nullish(cond, tested), "{src}: {cond:?}");
            assert_eq!(calls_of(&cfg.blocks[&cfg.entry], callee), 0, "{src}");
            assert_eq!(calls_of(&cfg.blocks[&exit], callee), 0, "{src}");
            let all: usize = cfg.blocks.values().map(|b| calls_of(b, callee)).sum();
            assert!(all > 0, "{src}: the skipped call is still lowered");
        }
    }

    /// `a?.b?.(x)`: one test per optional link, both leaving to one exit.
    #[test]
    fn every_optional_link_short_circuits_to_the_same_exit() {
        let cfg = build("function f(a) { a?.b?.(x()); }");
        let bs = branches(&cfg);
        assert_eq!(bs.len(), 2, "{:?}", cfg.blocks);
        assert!(tests_nullish(bs[0].1, "a"), "{:?}", bs[0].1);
        assert!(tests_nullish(bs[1].1, "a.b"), "{:?}", bs[1].1);
        assert_eq!(bs[0].2, bs[1].2, "one exit for the chain");
        assert_eq!(bs[1].0, bs[0].3, "the second link is tested past the first");
    }

    /// In value position the chain's value is `undefined` on the skipped path
    /// and the rest's value on the other, joined in one temp.
    #[test]
    fn a_chains_value_joins_undefined_on_the_skipped_path() {
        let cfg = build("function f(g) { return g?.(1).y; }");
        let Some(join) = cfg.blocks.values().find(
            |b| matches!(&b.term, Terminator::Return(Expr::Var(v), _) if v.starts_with("__t")),
        ) else {
            panic!("the chain's value is a temp: {:?}", cfg.blocks);
        };
        let Terminator::Return(Expr::Var(tmp), _) = &join.term else {
            unreachable!()
        };
        let lets: Vec<&Expr> = cfg
            .blocks
            .values()
            .flat_map(|b| &b.stmts)
            .filter_map(|s| match s {
                Stmt::Let { var, rhs, .. } if var == tmp => Some(rhs),
                _ => None,
            })
            .collect();
        assert_eq!(lets.len(), 2, "{lets:?}");
        assert!(lets.iter().any(|e| matches!(e, Expr::Lit(Prim::Unit))));
        assert!(
            lets.iter()
                .any(|e| matches!(e, Expr::FieldAccess { field, .. } if field == "y"))
        );
        // The nullish test selects the joined value, like any branch whose
        // arms meet (#197): both writes of the temp are charged to it.
        let selecting = crate::engine::dominance::selecting_branches(&cfg);
        let writers: Vec<BlockId> = cfg
            .blocks
            .values()
            .filter(|b| {
                b.stmts
                    .iter()
                    .any(|s| matches!(s, Stmt::Let { var, .. } if var == tmp))
            })
            .map(|b| b.id)
            .collect();
        assert_eq!(writers.len(), 2);
        for b in writers {
            assert!(
                selecting.get(&b).is_some_and(|bs| bs.contains(&cfg.entry)),
                "block {b} is selected by the test: {selecting:?}"
            );
        }
    }

    /// Nothing but a read to skip: no branch (`a?.b.c`, an inert index, a
    /// call left of the link), and a parenthesis ends the chain, so the call
    /// after `(a?.b)` is not part of it.
    #[test]
    fn a_chain_with_only_reads_to_skip_does_not_branch() {
        for src in [
            "function f(a) { return a?.b.c; }",
            "function f(a, i) { return a?.[i]; }",
            "function f(a) { return a?.[0]?.b; }",
            "function f(g) { return g()?.x; }",
            "function f(a) { (a?.b).c(x); }",
        ] {
            let cfg = build(src);
            assert!(branches(&cfg).is_empty(), "{src}: {:?}", cfg.blocks);
        }
    }

    /// Only a chain's own short-circuit is a `chain_link` test, and the paths
    /// a body reads through it are the chain's: `a?.b?.()` reads `a.b`, not
    /// a bare `a`. A test the source writes stays a read of `a`.
    #[test]
    fn a_chains_nullish_test_reads_as_the_chain() {
        use crate::ir::free_vars::{AccessPath, compute_free_paths};
        let links = |cfg: &CFG| -> Vec<bool> {
            cfg.blocks
                .values()
                .filter_map(|b| match &b.term {
                    Terminator::Branch { chain_link, .. } => Some(*chain_link),
                    _ => None,
                })
                .collect()
        };
        let path = |segs: &[&str]| AccessPath {
            root: "a".to_string(),
            segments: segs.iter().map(|s| s.to_string()).collect(),
        };
        let cfg = build("function f() { a?.b?.(); }");
        assert_eq!(links(&cfg), [true, true]);
        assert_eq!(compute_free_paths(&cfg), [path(&["b"])].into());
        let cfg = build("function f() { a?.c.d(1); }");
        assert_eq!(compute_free_paths(&cfg), [path(&["c", "d"])].into());
        for src in [
            "function f() { if (a == null) return; a.b(); }",
            "function f() { return a ?? b(); }",
            "function f() { return a ? b() : c(); }",
        ] {
            let cfg = build(src);
            assert!(links(&cfg).iter().all(|l| !l), "{src}");
            assert!(compute_free_paths(&cfg).contains(&path(&[])), "{src}");
        }
    }

    /// A tested left side that is a call runs once: bound to its `__call_`
    /// temp, which both the test and the rest of the chain read.
    #[test]
    fn a_tested_call_runs_once() {
        let cfg = build("function f() { get()?.m(x); }");
        let entry = &cfg.blocks[&cfg.entry];
        let Some(tmp) = entry.stmts.iter().find_map(|s| match s {
            Stmt::Let { var, .. } if var.starts_with("__call_") => Some(var.clone()),
            _ => None,
        }) else {
            panic!("`get()` is bound to a temp: {entry:?}");
        };
        let all: usize = cfg.blocks.values().map(|b| calls_of(b, "get")).sum();
        assert_eq!(all, 1);
        let bs = branches(&cfg);
        let [(_, cond, _, rest)] = bs[..] else {
            panic!("one branch expected: {:?}", cfg.blocks);
        };
        assert!(tests_nullish(cond, &tmp), "{cond:?}");
        assert_eq!(calls_of(&cfg.blocks[&rest], &tmp), 1);
    }

    /// The `children` prop of the one component element `f` returns.
    fn children_of(src: &str) -> Option<Expr> {
        let cfg = build(src);
        let Terminator::Return(Expr::CompApp { props, .. }, _) = &cfg.blocks[&cfg.entry].term
        else {
            panic!(
                "`f` returns a component element: {:?}",
                cfg.blocks[&cfg.entry]
            );
        };
        let Expr::ObjectLit { fields, .. } = props.as_ref() else {
            panic!("props literal: {props:?}");
        };
        fields
            .iter()
            .find(|(k, _)| k == "children")
            .map(|(_, v)| v.clone())
    }

    #[test]
    fn one_jsx_child_is_the_children_value_several_an_array() {
        // #440: as the JSX runtime passes them.
        let one = children_of("function f() { return <Form>{() => 1}</Form>; }");
        assert!(matches!(one, Some(Expr::FnLit { .. })), "{one:?}");
        let blank = children_of("function f() { return <Form>\n  {g}\n</Form>; }");
        assert!(matches!(blank, Some(Expr::Var(_))), "{blank:?}");
        let two = children_of("function f() { return <Form>{g} <i /></Form>; }");
        let Some(Expr::ArrayLit { arity, elems, .. }) = two else {
            panic!("{two:?}");
        };
        assert_eq!(arity, Arity::Exact(3));
        assert!(matches!(&elems[1], Expr::Lit(Prim::String(s)) if s == " "));
        assert!(children_of("function f() { return <Form>{}</Form>; }").is_none());
        assert!(matches!(
            children_of("function f() { return <Form>{...xs}</Form>; }"),
            Some(Expr::ArrayLit {
                arity: Arity::AtLeast(1),
                ..
            })
        ));
    }

    #[test]
    fn jsx_text_is_cleaned_as_the_transform_does() {
        assert_eq!(jsx_text("\n   \n  "), None);
        assert_eq!(jsx_text(" "), Some(" ".into()));
        assert_eq!(
            jsx_text("\n  Hello\n  world  \n"),
            Some("Hello world".into())
        );
        assert_eq!(jsx_text("a\tb"), Some("a b".into()));
    }

    #[test]
    fn member_assignment_emits_no_write() {
        // `obj.f = 1`: untracked cell → no `Assign` (RHS still lowered).
        let cfg = build("function f(obj) { obj.f = 1; }");
        assert!(
            entry_assigns(&cfg).is_empty(),
            "member-target assignment must not emit a tracked Assign"
        );
    }
}
