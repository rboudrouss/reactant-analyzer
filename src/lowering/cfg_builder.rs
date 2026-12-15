use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use oxc_ast::ast::*;
use oxc_span::GetSpan;

use crate::{
    ir::{
        FileTable, SourceMap,
        cfg::{BasicBlock, CFG, Edge, EdgeKind, Terminator},
        expr::{Expr, Prim, SummaryValue},
        stmt::Stmt,
        types::{BlockId, ExprId},
    },
    lowering::JsxOrigins,
    lowering::expr_lower::{
        empty_cfg, lower_assignment_target, lower_expr, lower_expr_stmt, property_name, rest_copy,
    },
    lowering::hoisting,
};

// ── Allocation-site ids ───────────────────────────────────────────────────────

/// The counter behind [`ExprId`], shared by every body lowered from one file.
///
/// `ExprId` keys the abstract heap, and **one component's heap holds the
/// allocation sites of its render body, of every nested function body, and of
/// every callee spliced into it**. A counter per `BlockBuilder` numbered all of
/// them from zero, so two unrelated objects shared a heap entry and the later
/// one silently answered member reads of the earlier — a false negative when
/// the impostor was the more stable of the two (#134).
///
/// Cloning shares the counter, which is how it reaches a nested body without
/// changing what a builder owns. One counter per file; the splice gives an
/// inlined callee its own range (see [`crate::ir::Offsets`]), and the
/// component registry each component its own
/// ([`crate::ir::ComponentId::site_base`]): a child's heap holds its parents'
/// sites too (#243).
///
/// Calls are numbered by a counter of their own, from just above
/// [`crate::ir::expr::SYNTHETIC_CALL`] (see [`Expr::Call`]): a call site
/// moves no literal's id, nor the temp names derived from them.
#[derive(Debug, Clone, Default)]
pub struct ExprIds(Rc<Cell<u64>>, Rc<Cell<u64>>);

impl ExprIds {
    /// The counter for ids minted in a body made of `cfgs` after their files'
    /// lowering: every one above the allocation and call sites they already
    /// hold.
    pub(super) fn above<'c>(cfgs: impl IntoIterator<Item = &'c crate::ir::cfg::CFG>) -> Self {
        let (mut allocs, mut calls) = (0, 0);
        for cfg in cfgs {
            allocs = allocs.max(crate::ir::alloc_id_span(cfg));
            calls = calls.max(crate::ir::call_id_span(cfg));
        }
        ExprIds(Rc::new(Cell::new(allocs)), Rc::new(Cell::new(calls)))
    }

    pub(super) fn next(&self) -> ExprId {
        let id = self.0.get();
        self.0.set(id + 1);
        ExprId(id)
    }

    /// The next call site of the file.
    pub(super) fn next_call(&self) -> ExprId {
        let n = self.1.get() + 1;
        self.1.set(n);
        ExprId(crate::ir::expr::CALL_SITES + n)
    }
}

/// The temps a file's lowering mints for an expression's value
/// (`BlockBuilder::fresh_temp`), with the span each stands for. Shared by
/// every body of the file, as [`ExprIds`] is; read back into the
/// [`FileTable`] once the file is lowered ([`LowerCtx::name_temps`]).
#[derive(Debug, Clone, Default)]
pub struct TempSpans(Rc<RefCell<Vec<(String, oxc_span::Span)>>>);

impl TempSpans {
    fn record(&self, var: &str, at: oxc_span::Span) {
        self.0.borrow_mut().push((var.to_string(), at));
    }
}

/// Everything one file's lowering shares with every body it builds: the span
/// table, the allocation-site counter, the temps it mints, and the JSX callee
/// origins.
///
/// One carrier rather than three parameters. Nested bodies are lowered through
/// their own `BlockBuilder`, so a per-file fact only reaches a `FnLit` body if
/// it travels with the builder that makes it; bundling is what keeps the next
/// such fact from needing its own threading pass.
#[derive(Debug, Clone)]
pub struct LowerCtx {
    pub smap: SourceMap,
    /// Shared with every other body of this file — see [`ExprIds`].
    pub ids: ExprIds,
    /// Shared with every other body of this file — see [`TempSpans`].
    pub temps: TempSpans,
    pub jsx: JsxOrigins,
    /// Shared with every other body of this file: the member calls whose
    /// receiver a scope binds where the call is written
    /// ([`JsxOrigins::scoped_call`], #451), by call site.
    pub scoped_calls: Rc<RefCell<std::collections::HashSet<ExprId>>>,
    /// What `this` is in the body being lowered.
    pub this: ThisScope,
    /// The body being lowered is a class's constructor (#335), not a
    /// function nested in it.
    pub ctor: Option<std::sync::Arc<CtorScope>>,
    /// The file's direct `eval` calls, by offset (#501).
    pub evals: Rc<std::collections::HashMap<u32, super::block_scopes::EvalScope>>,
}

/// What `this` is where an expression is lowered. An arrow keeps its
/// enclosing body's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThisScope {
    /// Module scope, or a class's static block or field initializer: `this`
    /// carries no tracked value, opaque ⊤.
    Opaque,
    /// A class's instance member — a method, an accessor, a field
    /// initializer, the constructor: `this` is the instance, the name
    /// [`THIS`](crate::ir::expr::THIS) the construction body binds (#335),
    /// and `super.m` reads its member `m`.
    Instance,
    /// Any other non-arrow function: `this` is what the call binds it to,
    /// the name [`THIS`](crate::ir::expr::THIS) its preamble binds to
    /// [`RECEIVER`](crate::ir::expr::RECEIVER) (#338).
    Receiver,
}

/// What lowering a constructor's statements needs of its class (#335).
#[derive(Debug, Clone)]
pub struct CtorScope {
    /// The superclass a `super(…)` constructs on `this`, as an expression of
    /// the class's scope; `None` for a base class.
    pub parent: Option<Expr>,
    /// The call that initializes the instance fields on `this`, which a
    /// derived class runs when its `super(…)` returns.
    pub fields: Option<Expr>,
    /// The constructor's parameters TypeScript declares as properties
    /// (`constructor(private s: S)`), each written on `this` under its name
    /// before the fields are initialized.
    pub properties: Vec<String>,
}

impl LowerCtx {
    pub fn new(smap: SourceMap, jsx: JsxOrigins) -> Self {
        Self {
            smap,
            ids: ExprIds::default(),
            temps: TempSpans::default(),
            jsx,
            scoped_calls: Rc::default(),
            this: ThisScope::Opaque,
            ctor: None,
            evals: Rc::default(),
        }
    }

    /// This context for a nested function's body: an arrow keeps the
    /// enclosing `this`, any other function binds its own, the receiver of
    /// its call (#338). Neither is the constructor.
    pub(super) fn nested(&self, arrow: bool) -> Self {
        Self {
            this: match arrow {
                true => self.this,
                false => ThisScope::Receiver,
            },
            ctor: None,
            ..self.clone()
        }
    }

    /// This context for a class instance member's body (#335).
    pub(super) fn member(&self, ctor: Option<CtorScope>) -> Self {
        Self {
            this: ThisScope::Instance,
            ctor: ctor.map(std::sync::Arc::new),
            ..self.clone()
        }
    }

    /// This context for a class's static block or static field
    /// initializer: `this` is the class, which the analysis does not follow.
    pub(super) fn static_member(&self) -> Self {
        Self {
            this: ThisScope::Opaque,
            ctor: None,
            ..self.clone()
        }
    }

    /// Record in `files` what each temp minted so far stands for: the text of
    /// `source` at its span. Called once a file's bodies are lowered.
    pub fn name_temps(&self, source: &str, files: &mut FileTable) {
        let file = self.smap.file();
        for (var, at) in self.temps.0.borrow_mut().drain(..) {
            if let Some(text) = source.get(at.start as usize..at.end as usize) {
                files.name_temp(file, var, text);
            }
        }
    }

    /// No spans, no proven JSX origins — for manual-IR tests, whose callees
    /// then resolve by name exactly as before.
    pub fn empty() -> Self {
        Self::new(SourceMap::empty(), JsxOrigins::default())
    }
}

// ── BlockBuilder ──────────────────────────────────────────────────────────────

pub(super) struct BlockBuilder {
    blocks: BTreeMap<BlockId, BasicBlock>,
    edges: Vec<Edge>,
    current: BlockId,
    counter: usize,
    current_stmts: Vec<Stmt>,
    terminated: bool,
    /// Enclosing breakables, innermost last. A `switch` is breakable but not
    /// continuable, so `continue_to` is `None` there.
    loop_stack: Vec<LoopFrame>,
    /// Label of the statement being lowered, when it labels a loop directly.
    pending_label: Option<String>,
    /// Where control goes when the statement being lowered throws: the
    /// handler of the innermost enclosing `try`, if any (#522).
    handler: Option<BlockId>,
    /// The name the value of a `throw` is bound to on its way to `handler`,
    /// which the `catch` there reads as its parameter (#562).
    thrown: Option<String>,
    /// What the enclosing scopes run when control leaves them, innermost
    /// last (#530).
    cleanups: Vec<Cleanup>,
    /// The names this body has bound to a function declaration.
    functions: HashSet<String>,
    pub(super) ctx: LowerCtx,
}

/// What the language runs when control leaves a scope, by its end or by a
/// jump out of it: a `using` disposes of its value, a `for…of` closes its
/// iterator (#530).
struct Cleanup {
    run: Stmt,
    /// The body suspends until what the cleanup calls settles: an `await
    /// using`, a `for await…of`.
    awaits: bool,
    /// Where a throw in the scope goes: a block that runs the cleanup on its
    /// way to `handler`.
    on_throw: Option<BlockId>,
    /// The handler enclosing the scope.
    handler: Option<BlockId>,
}

/// One enclosing `break`/`continue` target.
struct LoopFrame {
    label: Option<String>,
    /// How many cleanups enclose the statement: a `break` runs the others.
    cleanups: usize,
    break_to: BlockId,
    /// `None` for a `switch`: `continue` skips past it to the enclosing loop.
    continue_to: Option<BlockId>,
    /// A labelled statement that is no loop and no `switch`: only a `break`
    /// naming its label leaves it.
    labelled_only: bool,
}

impl BlockBuilder {
    pub(super) fn new(ctx: &LowerCtx) -> Self {
        Self {
            blocks: BTreeMap::new(),
            edges: Vec::new(),
            current: 0,
            counter: 1, // block 0 is entry
            current_stmts: Vec::new(),
            terminated: false,
            loop_stack: Vec::new(),
            pending_label: None,
            handler: None,
            thrown: None,
            cleanups: Vec::new(),
            functions: HashSet::new(),
            ctx: ctx.clone(),
        }
    }

    /// Enter a breakable construct, consuming a pending label.
    pub(super) fn push_loop(&mut self, break_to: BlockId, continue_to: Option<BlockId>) {
        let label = self.pending_label.take();
        self.loop_stack.push(LoopFrame {
            label,
            cleanups: self.cleanups.len(),
            break_to,
            continue_to,
            labelled_only: false,
        });
    }

    /// Enter a labelled statement that is no loop: `break label` goes to
    /// `break_to`.
    pub(super) fn push_label(&mut self, label: &str, break_to: BlockId) {
        self.loop_stack.push(LoopFrame {
            label: Some(label.to_string()),
            cleanups: self.cleanups.len(),
            break_to,
            continue_to: None,
            labelled_only: true,
        });
    }

    pub(super) fn pop_loop(&mut self) {
        self.loop_stack.pop();
    }

    /// Where a `break [label]` goes, and how many cleanups enclose what it
    /// leaves. `None` only for a `break` with no enclosing breakable, or an
    /// unknown label — neither is valid JavaScript.
    fn break_target(&self, label: Option<&str>) -> Option<(BlockId, usize)> {
        self.frame(label, false).map(|f| (f.break_to, f.cleanups))
    }

    /// Where a `continue [label]` goes: the innermost enclosing *loop*,
    /// skipping any `switch` in between.
    fn continue_target(&self, label: Option<&str>) -> Option<(BlockId, usize)> {
        self.frame(label, true)
            .and_then(|f| Some((f.continue_to?, f.cleanups)))
    }

    /// Enter a scope that runs `run` when control leaves it. `on_throw`: a
    /// throw no `try` of this body catches runs it too, as one a `try`
    /// catches always does.
    fn enter_cleanup(&mut self, run: Stmt, awaits: bool, on_throw: bool) {
        let handler = self.handler;
        let on_throw = (on_throw || handler.is_some()).then(|| self.new_block());
        self.handler = on_throw.or(handler);
        self.cleanups.push(Cleanup {
            run,
            awaits,
            on_throw,
            handler,
        });
    }

    /// Run the cleanups past the first `keep`, innermost first, where
    /// control leaves their scopes.
    fn run_cleanups(&mut self, keep: usize) {
        for at in (keep..self.cleanups.len()).rev() {
            let Cleanup {
                run,
                awaits,
                handler,
                ..
            } = &self.cleanups[at];
            let (run, awaits, handler) = (run.clone(), *awaits, *handler);
            self.with_handler(handler, |b| b.run_implicit(run, awaits));
        }
    }

    fn run_implicit(&mut self, run: Stmt, awaits: bool) {
        self.push_stmt(run);
        if awaits {
            self.split_at_await();
        }
    }

    /// Leave the scopes of the cleanups past the first `keep`, each run on
    /// the way of a throw out of its scope.
    fn leave_cleanups(&mut self, keep: usize) {
        for cleanup in self.cleanups.split_off(keep).into_iter().rev() {
            self.handler = cleanup.handler;
            let Some(block) = cleanup.on_throw else {
                continue;
            };
            let stmts = std::mem::take(&mut self.current_stmts);
            let (current, terminated) = (self.current, self.terminated);
            self.start_block(block);
            self.run_implicit(cleanup.run, cleanup.awaits);
            match cleanup.handler {
                Some(to) => {
                    let from = self.seal_with(Terminator::Jump(to));
                    self.add_edge(from, to, EdgeKind::Unconditional);
                }
                None => {
                    self.seal_with(Terminator::Unreachable);
                }
            }
            self.current_stmts = stmts;
            (self.current, self.terminated) = (current, terminated);
        }
    }

    /// End the scopes of the cleanups past the first `keep`: control runs
    /// off their end.
    fn end_cleanups(&mut self, keep: usize) {
        self.run_cleanups(keep);
        self.leave_cleanups(keep);
    }

    /// Return `value`, evaluated before the cleanups run.
    fn return_value(
        &mut self,
        value: Expr,
        at: oxc_span::Span,
        span: Option<crate::ir::SourceRange>,
    ) {
        let value = match value {
            value if self.cleanups.is_empty() || self.terminated => value,
            value @ (Expr::Lit(_) | Expr::FnLit { .. }) => value,
            value => {
                let var = self.temp_at("__ret", at);
                self.push_stmt(Stmt::Let {
                    var: var.clone(),
                    rhs: value,
                    span,
                });
                Expr::Var(var)
            }
        };
        self.run_cleanups(0);
        self.seal_with(Terminator::Return(value, span));
    }

    fn frame(&self, label: Option<&str>, continuable: bool) -> Option<&LoopFrame> {
        self.loop_stack.iter().rev().find(|f| match label {
            Some(l) => f.label.as_deref() == Some(l),
            None => !f.labelled_only && (!continuable || f.continue_to.is_some()),
        })
    }

    /// Record that the next loop lowered is the body of a labeled statement.
    pub(super) fn set_pending_label(&mut self, label: &str) {
        self.pending_label = Some(label.to_string());
    }

    pub(super) fn new_block(&mut self) -> BlockId {
        let id = self.counter;
        self.counter += 1;
        id
    }

    pub(super) fn next_expr_id(&mut self) -> ExprId {
        self.ctx.ids.next()
    }

    /// The site of the next call this file lowers ([`Expr::Call`]).
    pub(super) fn next_call_id(&self) -> ExprId {
        self.ctx.ids.next_call()
    }

    /// Appends `stmt` to the current block. Under a `try`, the statement may
    /// be the last to run before a throw, so the env it leaves also reaches
    /// the handler.
    pub(super) fn push_stmt(&mut self, stmt: Stmt) {
        if self.terminated {
            return;
        }
        self.current_stmts.push(stmt);
        if let Some(handler) = self.handler {
            self.may_go_to(handler);
        }
    }

    /// Seals the current block on a condition nothing knows, one arm to
    /// `to`, and continues in the other.
    fn may_go_to(&mut self, to: BlockId) {
        let go = self.new_block();
        let from = self.seal_with(Terminator::Branch {
            cond: Expr::SummaryVal(SummaryValue::Top),
            then_: go,
            else_: to,
            span: None,
            chain_link: false,
        });
        self.add_edge(from, go, EdgeKind::IfTrue);
        self.add_edge(from, to, EdgeKind::IfFalse);
        self.start_block(go);
    }

    /// Code the analysis does not see may assign `names` here: on one arm of
    /// a branch nothing knows, each holds an unknown value.
    pub(super) fn may_assign_unknown(
        &mut self,
        names: &[String],
        span: Option<crate::ir::SourceRange>,
    ) {
        if self.terminated || names.is_empty() {
            return;
        }
        let join = self.new_block();
        self.may_go_to(join);
        for name in names {
            self.push_stmt(Stmt::Assign {
                var: name.clone(),
                rhs: Expr::SummaryVal(SummaryValue::Top),
                span,
            });
        }
        let from = self.seal_with(Terminator::Jump(join));
        self.add_edge(from, join, EdgeKind::Unconditional);
        self.start_block(join);
    }

    /// Lowers `body` with throws going to `handler`, then restores the outer
    /// one.
    pub(super) fn with_handler(&mut self, handler: Option<BlockId>, body: impl FnOnce(&mut Self)) {
        let outer = std::mem::replace(&mut self.handler, handler);
        body(self);
        self.handler = outer;
    }

    /// Seal current block with terminator. Returns sealed block id.
    pub(super) fn seal_with(&mut self, term: Terminator) -> BlockId {
        debug_assert!(!self.terminated, "sealing already-terminated block");
        let id = self.current;
        let stmts = std::mem::take(&mut self.current_stmts);
        self.blocks.insert(id, BasicBlock { id, stmts, term });
        self.terminated = true;
        id
    }

    /// Switch active block. Clears terminated flag.
    pub(super) fn start_block(&mut self, id: BlockId) {
        self.current = id;
        self.terminated = false;
    }

    /// The consumer of a generator may stop driving it here, for good (#317):
    /// before its first step and at every `yield`. Sealed as a branch on a
    /// condition nothing knows, one arm returning, so nothing past this point
    /// is certain to run. A no-op on a terminated block, as for an `await`.
    pub(super) fn may_stop(&mut self) {
        if self.terminated {
            return;
        }
        let go = self.new_block();
        let stop = self.new_block();
        let from = self.seal_with(Terminator::Branch {
            cond: Expr::SummaryVal(SummaryValue::Top),
            then_: go,
            else_: stop,
            span: None,
            chain_link: false,
        });
        self.add_edge(from, go, EdgeKind::IfTrue);
        self.add_edge(from, stop, EdgeKind::IfFalse);
        self.start_block(stop);
        self.run_cleanups(0);
        self.seal_with(Terminator::Return(Expr::Lit(Prim::Unit), None));
        self.start_block(go);
        self.split(EdgeKind::Resume);
    }

    /// Seal the current block and continue in a fresh one across an `Await`
    /// edge (#117). Control is unconditional — dominance and reachability are
    /// unchanged — but the successor is marked as running after a suspension.
    ///
    /// A no-op on an already-terminated block: a `return await f()` has no
    /// successor to defer, and sealing twice would trip the builder's own
    /// invariant.
    pub(super) fn split_at_await(&mut self) {
        self.split(EdgeKind::Await);
    }

    fn split(&mut self, kind: EdgeKind) {
        if self.terminated {
            return;
        }
        let next = self.new_block();
        let from = self.seal_with(Terminator::Jump(next));
        self.add_edge(from, next, kind);
        self.start_block(next);
    }

    pub(super) fn add_edge(&mut self, from: BlockId, to: BlockId, kind: EdgeKind) {
        self.edges.push(Edge { from, to, kind });
    }

    pub(super) fn is_terminated(&self) -> bool {
        self.terminated
    }

    pub(super) fn into_cfg(mut self, entry: BlockId) -> CFG {
        if !self.terminated {
            let id = self.current;
            let stmts = std::mem::take(&mut self.current_stmts);
            self.blocks.insert(
                id,
                BasicBlock {
                    id,
                    stmts,
                    // A body that falls off the end returns `undefined` — that
                    // is a `Return`, not `Unreachable`. Sealing it `Unreachable`
                    // told the splice that control never came back, so the join
                    // block carrying the post-call statements *and the caller's
                    // own terminator* was left with no predecessor: 198 corpus
                    // components were severed from their own `Return`, and every
                    // `stability_verdict` on them read an exit env missing a
                    // real path (a false negative). `Unreachable` now means only
                    // what it says — a `throw`, a stray `break`.
                    term: Terminator::Return(Expr::Lit(Prim::Unit), None),
                },
            );
        }
        CFG {
            entry,
            blocks: self.blocks,
            edges: self.edges,
            constructs: true,
        }
    }

    /// The temp that holds the value of the expression at `at` (`a ?? b`,
    /// `c ? x : y`, `a?.f()`): named by its source span, as a call temp is
    /// (`__call_`), so no other body of the file binds the same name, and the
    /// span's text is what a message prints for it ([`LowerCtx::name_temps`]).
    pub(super) fn fresh_temp(&mut self, at: oxc_span::Span) -> String {
        self.temp_at("__t", at)
    }

    /// The temp a `switch` evaluates its discriminant `at` into once. Apart
    /// from [`Self::fresh_temp`]: a discriminant `a ?? b` already has a temp
    /// at that span.
    pub(super) fn switch_temp(&mut self, at: oxc_span::Span) -> String {
        self.temp_at("__sw", at)
    }

    /// The temp a `for…of` reads the iterated value `at` into once, apart
    /// from [`Self::fresh_temp`] for the reason [`Self::switch_temp`] is.
    pub(super) fn iter_temp(&mut self, at: oxc_span::Span) -> String {
        self.temp_at(crate::ir::names::ITERATED, at)
    }

    pub(super) fn temp_at(&mut self, prefix: &str, at: oxc_span::Span) -> String {
        let t = format!("{prefix}{}_{}", at.start, at.end);
        self.ctx.temps.record(&t, at);
        t
    }

    pub(super) fn span_at(&self, offset: u32) -> Option<crate::ir::SourceRange> {
        self.ctx.smap.span_at(offset)
    }
}

// ── Public entry point ────────────────────────────────────────────────────────

pub fn build_cfg(body: &FunctionBody, ctx: &LowerCtx) -> CFG {
    build_stmts_cfg(&body.statements, ctx)
}

/// [`build_cfg`] for a bare statement list — a class `static { … }` block,
/// which has no `FunctionBody` wrapper.
pub fn build_stmts_cfg(stmts: &[Statement], ctx: &LowerCtx) -> CFG {
    let mut builder = BlockBuilder::new(ctx);
    builder.start_block(0);
    lower_stmts(stmts, &mut builder);
    builder.into_cfg(0)
}

// ── Statement lowering ────────────────────────────────────────────────────────

/// The statements of one scope. A function declaration among them is bound
/// where [`hoisting::schedule`] says, and its statement does nothing (#529).
fn lower_stmts(stmts: &[Statement], builder: &mut BlockBuilder) {
    let enclosing = builder.cleanups.len();
    let mut functions = hoisting::schedule(stmts).into_iter().peekable();
    for (at, stmt) in stmts.iter().enumerate() {
        if builder.is_terminated() {
            break;
        }
        while let Some((_, f)) = functions.next_if(|(before, _)| *before == at) {
            lower_function_declaration(f, builder);
        }
        if !matches!(stmt, Statement::FunctionDeclaration(_)) {
            lower_stmt(stmt, builder);
        }
    }
    builder.end_cleanups(enclosing);
}

fn lower_function_declaration(func: &Function, builder: &mut BlockBuilder) {
    let Some(id) = &func.id else {
        return;
    };
    let ctx = builder.ctx.clone();
    let kind = FnKind::of(func.r#async, func.generator);
    let (params, body_cfg) = match func.body.as_deref() {
        Some(body) => build_fn_body_cfg(&func.params, body, kind, false, &ctx),
        None => (vec![], empty_cfg()),
    };
    let expr_id = builder.next_expr_id();
    builder.functions.insert(id.name.to_string());
    builder.push_stmt(Stmt::Let {
        var: id.name.to_string(),
        rhs: Expr::FnLit {
            id: expr_id,
            params,
            body_cfg: std::sync::Arc::new(body_cfg),
        },
        span: builder.span_at(func.span.start),
    });
}

fn lower_stmt(stmt: &Statement, builder: &mut BlockBuilder) {
    match stmt {
        Statement::VariableDeclaration(decl) => {
            for vd in &decl.declarations {
                lower_var_declarator(vd, builder);
            }
        }
        Statement::ExpressionStatement(es) => {
            lower_expr_stmt(&es.expression, builder.span_at(es.span.start), builder);
        }
        Statement::ReturnStatement(ret) if builder.ctx.ctor.is_some() => {
            lower_ctor_return(ret, builder);
        }
        Statement::ReturnStatement(ret) => {
            let expr = ret
                .argument
                .as_ref()
                .map(|e| lower_expr(e, builder))
                .unwrap_or(Expr::Lit(Prim::Unit));
            let at = ret.argument.as_ref().map_or(ret.span, |e| e.span());
            builder.return_value(expr, at, builder.span_at(ret.span.start));
        }
        Statement::IfStatement(if_) => {
            lower_if(&if_.test, &if_.consequent, if_.alternate.as_ref(), builder);
        }
        Statement::BlockStatement(block) => {
            lower_stmts(&block.body, builder);
        }
        Statement::WhileStatement(w) => {
            lower_while(&w.test, &w.body, builder);
        }
        Statement::ForStatement(f) => {
            lower_for(
                f.init.as_ref(),
                f.test.as_ref(),
                f.update.as_ref(),
                &f.body,
                builder,
            );
        }
        Statement::ForInStatement(f) => {
            lower_iter_loop(&f.left, &f.right, &f.body, None, builder);
        }
        Statement::ForOfStatement(f) => {
            lower_iter_loop(&f.left, &f.right, &f.body, Some(f.r#await), builder);
        }
        Statement::DoWhileStatement(dw) => {
            // The test gets its own block: `continue` in a `do…while` runs it,
            // so it needs to be a jump target, and the exit then has a real
            // predecessor even when the body always leaves early.
            let body_block = builder.new_block();
            let test_block = builder.new_block();
            let exit_block = builder.new_block();
            let pre = builder.seal_with(Terminator::Jump(body_block));
            builder.add_edge(pre, body_block, EdgeKind::Unconditional);

            builder.start_block(body_block);
            builder.push_loop(exit_block, Some(test_block));
            lower_stmt(&dw.body, builder);
            builder.pop_loop();
            if !builder.is_terminated() {
                let b = builder.seal_with(Terminator::Jump(test_block));
                builder.add_edge(b, test_block, EdgeKind::Unconditional);
            }

            builder.start_block(test_block);
            let cond = lower_expr(&dw.test, builder);
            let span = builder.span_at(dw.test.span().start);
            let t = builder.seal_with(Terminator::Branch {
                cond,
                then_: body_block,
                else_: exit_block,
                span,
                chain_link: false,
            });
            builder.add_edge(t, body_block, EdgeKind::Back);
            builder.add_edge(t, exit_block, EdgeKind::IfFalse);

            builder.start_block(exit_block);
        }
        Statement::ThrowStatement(th) => {
            let value = lower_expr(&th.argument, builder);
            let span = builder.span_at(th.span.start);
            let hand = match builder.thrown.clone() {
                Some(var) => Stmt::Assign {
                    var,
                    rhs: value,
                    span,
                },
                None => Stmt::ExprStmt(handed_out(builder.next_call_id(), value), span),
            };
            builder.push_stmt(hand);
            if builder.handler.is_none() {
                builder.run_cleanups(0);
            }
            builder.seal_with(Terminator::Unreachable);
        }
        Statement::TryStatement(tr) => lower_try(tr, builder),
        Statement::SwitchStatement(sw) => {
            lower_switch(sw, builder);
        }
        // A label on a loop names the loop's own frame; on any other
        // statement, a frame of its own that only `break label` leaves, to
        // the code after it.
        Statement::LabeledStatement(l) => {
            if matches!(
                l.body,
                Statement::WhileStatement(_)
                    | Statement::DoWhileStatement(_)
                    | Statement::ForStatement(_)
                    | Statement::ForInStatement(_)
                    | Statement::ForOfStatement(_)
            ) {
                builder.set_pending_label(l.label.name.as_str());
                lower_stmt(&l.body, builder);
            } else {
                let after = builder.new_block();
                builder.push_label(l.label.name.as_str(), after);
                lower_stmt(&l.body, builder);
                builder.pop_loop();
                if !builder.is_terminated() {
                    let b = builder.seal_with(Terminator::Jump(after));
                    builder.add_edge(b, after, EdgeKind::Unconditional);
                }
                builder.start_block(after);
            }
        }
        // A `break`/`continue` is a real edge to the loop's exit or header.
        // Sealing `Unreachable` instead dropped the state the jump carries out
        // of the loop, and left an exit the CFG says is unreachable while the
        // real one has no edge — all-paths reasoning then reads a phantom exit
        // set (`ExitDominance`, `must_setter_on_all_paths`).
        Statement::BreakStatement(b) => {
            let target = builder.break_target(b.label.as_ref().map(|l| l.name.as_str()));
            jump_out(builder, target, EdgeKind::Unconditional);
        }
        // A `continue` is a back edge of the loop it continues: the fixpoint
        // widens only on `Back` edges, and a loop whose counter advances on
        // the `continue` path alone (`left += 1; continue;`) never converged
        // through an `Unconditional` one.
        Statement::ContinueStatement(c) => {
            let target = builder.continue_target(c.label.as_ref().map(|l| l.name.as_str()));
            jump_out(builder, target, EdgeKind::Back);
        }
        // Reached only outside a statement list (`if (c) function f() {}`,
        // sloppy code): a list binds its own.
        Statement::FunctionDeclaration(func) => lower_function_declaration(func, builder),
        // A class binds nothing the env models, but its method bodies are code:
        // this used to fall into the empty arm, so `class X { m() { setC(1) } }`
        // read as a component that never writes `c`.
        Statement::ClassDeclaration(class) => {
            let span = builder.span_at(class.span.start);
            let value = crate::lowering::expr_lower::lower_class(class, builder);
            match &class.id {
                Some(id) => builder.push_stmt(Stmt::Let {
                    var: id.name.to_string(),
                    rhs: value,
                    span,
                }),
                // `export default class { … }` — unnamed, still executable.
                None => builder.push_stmt(Stmt::ExprStmt(value, span)),
            }
        }
        // `with (o) { … }` is illegal in a module and in strict mode, so it
        // cannot occur in React sources — but if it ever parses, the body is
        // still real code. Lowering it treats each name as an ordinary binding
        // rather than a lookup on `o`, which can only invent a read, never lose
        // one; dropping the body loses the whole path.
        Statement::WithStatement(w) => {
            let obj = lower_expr(&w.object, builder);
            builder.push_stmt(Stmt::ExprStmt(obj, builder.span_at(w.span.start)));
            lower_stmt(&w.body, builder);
        }
        // Nothing executable — and spelled out, with no `_` arm, so a statement
        // kind that *does* carry code cannot join this list by accident. That is
        // how class bodies were lost in the first place.
        Statement::EmptyStatement(_)
        | Statement::DebuggerStatement(_)
        // Types erase before anything runs.
        | Statement::TSTypeAliasDeclaration(_)
        | Statement::TSInterfaceDeclaration(_)
        | Statement::TSEnumDeclaration(_)
        | Statement::TSModuleDeclaration(_)
        | Statement::TSGlobalDeclaration(_)
        | Statement::TSImportEqualsDeclaration(_)
        // `import`/`export` are module-level only: a syntax error inside the
        // function bodies this lowers, so they never reach here.
        | Statement::ImportDeclaration(_)
        | Statement::ExportAllDeclaration(_)
        | Statement::ExportDefaultDeclaration(_)
        | Statement::ExportNamedDeclaration(_)
        | Statement::TSExportAssignment(_)
        | Statement::TSNamespaceExportDeclaration(_) => {}
    }
}

// ── Control-flow helpers ──────────────────────────────────────────────────────

/// `try` / `catch` / `finally` as real control flow (#2).
///
/// It used to be one straight line: the try body, then the catch body, then the
/// finalizer, each gated on `!builder.is_terminated()`. That gate is what broke
/// it — a `try` whose body returns terminates the block, so **the whole `catch`
/// and `finally` were never lowered at all**, and the arm's own comment said it
/// walked the catch "so hook extraction can find hooks inside catch blocks",
/// which is precisely what stopped happening. When the gate did pass, the two
/// bodies were sequenced *unconditionally* after the try body, so all-paths
/// reasoning was told a catch-only write happens on every path.
///
/// The shape below says both true things at once. A branch on an unknowable
/// condition — the body may or may not throw — puts the handler on *a* path and
/// not on all of them, and both arms converge on the finalizer, which is on all
/// of them. That is what `try`/`catch`/`finally` means. The throw may come
/// after any statement of the body, so the handler is entered from before the
/// body and after each of them ([`BlockBuilder::push_stmt`], #522); a throw
/// out of the handler reaches the finalizer the same way.
///
/// One honest divergence: a `return` inside the try body seals its block, so
/// that path does not reach the finalizer, where JS would run it first. The
/// finalizer is still reachable through the throwing arm, so its hooks and
/// writes are still found; what is lost is only its presence on the returning
/// path, which costs `must`-strength (an Error demoted to a Warning) and never
/// a finding.
///
/// The parameter of the `catch` is what a `throw` of the body raises, or
/// anything, which a call may throw; a value no `catch` of this body takes
/// is handed to code the analysis does not see (#562).
fn lower_try(tr: &TryStatement, builder: &mut BlockBuilder) {
    let span = builder.span_at(tr.span.start);
    let try_block = builder.new_block();
    // With no handler, a throw runs the finalizer and keeps propagating, so the
    // throwing arm goes straight there.
    let catch_block = builder.new_block();
    let after = builder.new_block();
    let caught = tr.handler.as_ref().and_then(|handler| {
        let param = handler.param.as_ref()?;
        let var = builder.temp_at("__thrown", param.span);
        builder.push_stmt(Stmt::Let {
            var: var.clone(),
            rhs: Expr::SummaryVal(SummaryValue::Top),
            span,
        });
        Some((param, var))
    });

    let branch = builder.seal_with(Terminator::Branch {
        cond: Expr::SummaryVal(crate::ir::expr::SummaryValue::Top),
        then_: try_block,
        else_: catch_block,
        span,
        chain_link: false,
    });
    builder.add_edge(branch, try_block, EdgeKind::IfTrue);
    builder.add_edge(branch, catch_block, EdgeKind::IfFalse);

    builder.start_block(try_block);
    let outer = std::mem::replace(&mut builder.thrown, caught.as_ref().map(|(_, v)| v.clone()));
    builder.with_handler(Some(catch_block), |b| lower_stmts(&tr.block.body, b));
    if !builder.is_terminated() {
        let b = builder.seal_with(Terminator::Jump(after));
        builder.add_edge(b, after, EdgeKind::Unconditional);
    }

    builder.start_block(catch_block);
    if let Some(handler) = &tr.handler {
        // A throw out of the handler still runs the finalizer, on the join.
        let rethrow = match tr.finalizer {
            Some(_) => Some(after),
            None => builder.handler,
        };
        builder.thrown = outer.clone().filter(|_| tr.finalizer.is_none());
        builder.with_handler(rethrow, |builder| {
            if let Some((param, var)) = caught {
                let pspan = builder.span_at(param.span.start);
                lower_binding_pattern(&param.pattern, Expr::Var(var), pspan, builder);
            }
            lower_stmts(&handler.body.body, builder);
        });
    }
    builder.thrown = outer;
    if !builder.is_terminated() {
        let b = builder.seal_with(Terminator::Jump(after));
        builder.add_edge(b, after, EdgeKind::Unconditional);
    }

    // The finalizer sits on the join, which both arms reach: in JS a `finally`
    // always runs.
    builder.start_block(after);
    if let Some(finalizer) = &tr.finalizer {
        lower_stmts(&finalizer.body, builder);
    }
}

fn lower_if(
    test: &Expression,
    consequent: &Statement,
    alternate: Option<&Statement>,
    builder: &mut BlockBuilder,
) {
    let cond = lower_expr(test, builder);
    let span = builder.span_at(test.span().start);
    let then_block = builder.new_block();
    let else_block = builder.new_block();
    let join_block = builder.new_block();

    let branch_id = builder.seal_with(Terminator::Branch {
        cond,
        then_: then_block,
        else_: else_block,
        span,
        chain_link: false,
    });
    builder.add_edge(branch_id, then_block, EdgeKind::IfTrue);
    builder.add_edge(branch_id, else_block, EdgeKind::IfFalse);

    // Then branch
    builder.start_block(then_block);
    lower_stmt(consequent, builder);
    if !builder.is_terminated() {
        let b = builder.seal_with(Terminator::Jump(join_block));
        builder.add_edge(b, join_block, EdgeKind::Unconditional);
    }

    // Else branch
    builder.start_block(else_block);
    if let Some(alt) = alternate {
        lower_stmt(alt, builder);
    }
    if !builder.is_terminated() {
        let b = builder.seal_with(Terminator::Jump(join_block));
        builder.add_edge(b, join_block, EdgeKind::Unconditional);
    }

    // Continue at join block (may have no predecessors if both branches terminated)
    builder.start_block(join_block);
}

/// Seal the current block with a jump to a `break`/`continue` target. With no
/// target the statement is not valid JavaScript (a stray `break`, or a label
/// that names no enclosing loop); keep the old `Unreachable` rather than invent
/// an edge.
fn jump_out(builder: &mut BlockBuilder, target: Option<(BlockId, usize)>, kind: EdgeKind) {
    match target {
        Some((to, enclosing)) => {
            builder.run_cleanups(enclosing);
            let from = builder.seal_with(Terminator::Jump(to));
            builder.add_edge(from, to, kind);
        }
        None => {
            builder.seal_with(Terminator::Unreachable);
        }
    }
}

fn lower_while(test: &Expression, body: &Statement, builder: &mut BlockBuilder) {
    let header = builder.new_block();
    let body_block = builder.new_block();
    let exit_block = builder.new_block();

    let pre = builder.seal_with(Terminator::Jump(header));
    builder.add_edge(pre, header, EdgeKind::Unconditional);

    builder.start_block(header);
    let cond = lower_expr(test, builder);
    let span = builder.span_at(test.span().start);
    let h = builder.seal_with(Terminator::Branch {
        cond,
        then_: body_block,
        else_: exit_block,
        span,
        chain_link: false,
    });
    builder.add_edge(h, body_block, EdgeKind::IfTrue);
    builder.add_edge(h, exit_block, EdgeKind::IfFalse);

    builder.start_block(body_block);
    builder.push_loop(exit_block, Some(header));
    lower_stmt(body, builder);
    builder.pop_loop();
    if !builder.is_terminated() {
        let b = builder.seal_with(Terminator::Jump(header));
        builder.add_edge(b, header, EdgeKind::Back);
    }

    builder.start_block(exit_block);
}

fn lower_for(
    init: Option<&ForStatementInit>,
    test: Option<&Expression>,
    update: Option<&Expression>,
    body: &Statement,
    builder: &mut BlockBuilder,
) {
    // Lower init in current block
    let enclosing = builder.cleanups.len();
    if let Some(init) = init {
        match init {
            ForStatementInit::VariableDeclaration(vd) => {
                for d in &vd.declarations {
                    lower_var_declarator(d, builder);
                }
            }
            _ => {
                if let Some(e) = init.as_expression() {
                    let expr = lower_expr(e, builder);
                    builder.push_stmt(Stmt::ExprStmt(expr, None));
                }
            }
        }
    }

    let header = builder.new_block();
    let body_block = builder.new_block();
    let update_block = builder.new_block();
    let exit_block = builder.new_block();

    let pre = builder.seal_with(Terminator::Jump(header));
    builder.add_edge(pre, header, EdgeKind::Unconditional);

    builder.start_block(header);
    let span = test
        .map(|e| e.span().start)
        .and_then(|o| builder.span_at(o));
    let cond = test
        .map(|e| lower_expr(e, builder))
        .unwrap_or(Expr::Lit(Prim::Bool(true)));
    let h = builder.seal_with(Terminator::Branch {
        cond,
        then_: body_block,
        else_: exit_block,
        span,
        chain_link: false,
    });
    builder.add_edge(h, body_block, EdgeKind::IfTrue);
    builder.add_edge(h, exit_block, EdgeKind::IfFalse);

    builder.start_block(body_block);
    // `continue` in a `for` runs the update before the next test.
    builder.push_loop(exit_block, Some(update_block));
    lower_stmt(body, builder);
    builder.pop_loop();
    if !builder.is_terminated() {
        let b = builder.seal_with(Terminator::Jump(update_block));
        builder.add_edge(b, update_block, EdgeKind::Unconditional);
    }

    builder.start_block(update_block);
    if let Some(upd) = update {
        let expr = lower_expr(upd, builder);
        builder.push_stmt(Stmt::ExprStmt(expr, None));
    }
    let u = builder.seal_with(Terminator::Jump(header));
    builder.add_edge(u, header, EdgeKind::Back);

    builder.start_block(exit_block);
    builder.end_cleanups(enclosing);
}

/// Simplified for-in / for-of: single loop with unknown bound.
///
/// The head is lowered in full (TODO.md loop-head FP/FN):
/// - the iterated expression is evaluated once, in the preheader, so
///   `for (const x of foo)` registers a read of `foo` (dep soundness);
/// - the loop variable is bound at the top of the body, so a loop var
///   shadowing an outer binding is not read as a capture of it. A `for…of`
///   variable is an element of the iterated value, `iterated[⊤]`: the join
///   of the entries of every array the heap places it at, ⊤ wherever it may
///   be something else — what an array method passes its callback, so
///   `for (const set of [setN]) set(x)` writes as `[setN].forEach(set =>
///   set(x))` does. A `for await…of` variable is that element awaited
///   ([`handed_out`], #317). A `for…in` key is a string the analysis does
///   not know: `Top`.
///
/// `of` is `None` for a `for…in`, else whether the `for…of` awaits.
fn lower_iter_loop(
    left: &ForStatementLeft,
    right: &Expression,
    body: &Statement,
    of: Option<bool>,
    builder: &mut BlockBuilder,
) {
    // Preheader: the iterated expression is read once at loop entry, into
    // the temp every iteration reads its element off.
    let iterated = lower_expr(right, builder);
    let iter_span = builder.span_at(right.span().start);
    let mut step = None;
    let awaits = of == Some(true);
    let element = if of.is_some() {
        let held = builder.iter_temp(right.span());
        builder.push_stmt(Stmt::Let {
            var: held.clone(),
            rhs: iterated,
            span: iter_span,
        });
        step = Some(iterate(&held, iter_span));
        let element = Expr::IndexAccess {
            arr: Box::new(Expr::Var(held)),
            idx: Box::new(Expr::SummaryVal(SummaryValue::Top)),
        };
        match awaits {
            true => handed_out(builder.next_call_id(), element),
            false => element,
        }
    } else {
        builder.push_stmt(Stmt::ExprStmt(iterated, iter_span));
        Expr::SummaryVal(crate::ir::expr::SummaryValue::Top)
    };

    let header = builder.new_block();
    let body_block = builder.new_block();
    let exit_block = builder.new_block();

    let pre = builder.seal_with(Terminator::Jump(header));
    builder.add_edge(pre, header, EdgeKind::Unconditional);

    // A `for…of` asks its iterator for the next element before each
    // iteration, and closes it where the body leaves the loop (#530).
    builder.start_block(header);
    if let Some(step) = &step {
        builder.run_implicit(step.clone(), awaits);
    }
    let h = builder.seal_with(Terminator::Branch {
        cond: Expr::SummaryVal(SummaryValue::Top),
        then_: body_block,
        else_: exit_block,
        span: None,
        chain_link: false,
    });
    builder.add_edge(h, body_block, EdgeKind::IfTrue);
    builder.add_edge(h, exit_block, EdgeKind::IfFalse);

    builder.start_block(body_block);
    let enclosing = builder.cleanups.len();
    builder.push_loop(exit_block, Some(header));
    if let Some(step) = step {
        builder.enter_cleanup(step, awaits, false);
    }
    let iteration = builder.cleanups.len();
    match left {
        ForStatementLeft::VariableDeclaration(decl) => {
            for d in &decl.declarations {
                let span = builder.span_at(d.span.start);
                lower_binding_pattern(&d.id, element.clone(), span, builder);
                schedule_disposal(d, builder);
            }
        }
        // Pre-declared target (`for (x of arr)`, `for (o.f of arr)`,
        // `for ([a, b] of arr)`): written as an assignment's target is.
        other => {
            if let Some(target) = other.as_assignment_target() {
                let span = builder.span_at(other.span().start);
                lower_assignment_target(target, element, span, builder);
            }
        }
    }
    lower_stmt(body, builder);
    builder.end_cleanups(iteration);
    if !builder.is_terminated() {
        let b = builder.seal_with(Terminator::Jump(header));
        builder.add_edge(b, header, EdgeKind::Back);
    }
    builder.leave_cleanups(enclosing);
    builder.pop_loop();

    builder.start_block(exit_block);
}

fn lower_switch(sw: &SwitchStatement, builder: &mut BlockBuilder) {
    let exit_block = builder.new_block();
    let disc = lower_expr(&sw.discriminant, builder);
    // Evaluated once, then compared against each case's test.
    let disc_var = builder.switch_temp(sw.discriminant.span());
    builder.push_stmt(Stmt::Let {
        var: disc_var.clone(),
        rhs: disc,
        span: builder.span_at(sw.discriminant.span().start),
    });

    if sw.cases.is_empty() {
        let b = builder.seal_with(Terminator::Jump(exit_block));
        builder.add_edge(b, exit_block, EdgeKind::Unconditional);
        builder.start_block(exit_block);
        return;
    }

    // The cases are one scope, whichever of them is entered.
    let consequents = sw.cases.iter().flat_map(|case| &case.consequent);
    for (_, f) in hoisting::declared_functions(consequents) {
        lower_function_declaration(f, builder);
    }

    // One block per case, fronted by a chain of dispatches: dispatch `i`
    // tests `disc == test_i`, either enters case `i` or moves on to dispatch
    // `i + 1`, and the last one falls to the exit. The test is what the case
    // depends on: an element rendered under `switch (step.type)` has its mount
    // condition read `step`. A `default` clause has no test, so its dispatch
    // is opaque (a condition nothing knows, taken both ways): it is
    // over-approximated as optional.
    //
    // Chaining the consequents into one straight line instead was an
    // under-approximation twice over: entering `case 2` without running `case 1`
    // was unrepresentable, and the first `break` sealed the chain, so every
    // later case was dropped from the CFG entirely.
    let case_blocks: Vec<BlockId> = sw.cases.iter().map(|_| builder.new_block()).collect();
    // The first dispatch is the block the discriminant was evaluated in; the
    // rest need blocks of their own.
    let later_dispatch: Vec<BlockId> = (1..case_blocks.len())
        .map(|_| builder.new_block())
        .collect();

    for (i, &case_block) in case_blocks.iter().enumerate() {
        let skip_to = later_dispatch.get(i).copied().unwrap_or(exit_block);
        let cond = match &sw.cases[i].test {
            Some(test) => Expr::BinOp {
                op: crate::ir::expr::BinOp::Eq,
                lhs: Box::new(Expr::Var(disc_var.clone())),
                rhs: Box::new(lower_expr(test, builder)),
            },
            None => Expr::SummaryVal(SummaryValue::Top),
        };
        let d = builder.seal_with(Terminator::Branch {
            cond,
            then_: case_block,
            else_: skip_to,
            span: None,
            chain_link: false,
        });
        builder.add_edge(d, case_block, EdgeKind::IfTrue);
        builder.add_edge(d, skip_to, EdgeKind::IfFalse);
        if let Some(&next) = later_dispatch.get(i) {
            builder.start_block(next);
        }
    }

    // Lower each case's body into its own block. `break` is the generic
    // statement arm now that the switch pushes a frame, so a guarded
    // `if (x) break;` reaches the exit too. A case that runs off its end falls
    // through to the next one, as JavaScript does.
    builder.push_loop(exit_block, None);
    for (i, case) in sw.cases.iter().enumerate() {
        builder.start_block(case_blocks[i]);
        for stmt in &case.consequent {
            if builder.is_terminated() {
                break;
            }
            if !matches!(stmt, Statement::FunctionDeclaration(_)) {
                lower_stmt(stmt, builder);
            }
        }
        if !builder.is_terminated() {
            let fallthrough = case_blocks.get(i + 1).copied().unwrap_or(exit_block);
            let b = builder.seal_with(Terminator::Jump(fallthrough));
            builder.add_edge(b, fallthrough, EdgeKind::Unconditional);
        }
    }
    builder.pop_loop();

    builder.start_block(exit_block);
}

// ── Variable declarations ─────────────────────────────────────────────────────

fn lower_var_declarator(vd: &VariableDeclarator, builder: &mut BlockBuilder) {
    // `var f;` leaves a function of the same name as it is.
    if vd.kind == VariableDeclarationKind::Var
        && vd.init.is_none()
        && vd
            .id
            .get_binding_identifier()
            .is_some_and(|id| builder.functions.contains(id.name.as_str()))
    {
        return;
    }
    let rhs = match &vd.init {
        Some(e) => lower_expr(e, builder),
        None => Expr::Lit(Prim::Unit),
    };
    let span = builder.span_at(vd.span.start);
    lower_binding_pattern(&vd.id, rhs, span, builder);
    schedule_disposal(vd, builder);
}

/// A `using` declaration disposes of its value where control leaves the
/// scope it stands in (#530).
fn schedule_disposal(vd: &VariableDeclarator, builder: &mut BlockBuilder) {
    if matches!(
        vd.kind,
        VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing
    ) && let Some(id) = vd.id.get_binding_identifier()
    {
        let op = crate::ir::expr::UnaryOp::Dispose;
        let run = implicit(op, id.name.as_str(), builder.span_at(vd.span.start));
        builder.enter_cleanup(run, vd.kind == VariableDeclarationKind::AwaitUsing, true);
    }
}

/// Recursively lower a binding pattern into Let stmts.
fn lower_binding_pattern(
    pat: &BindingPattern,
    rhs: Expr,
    span: Option<crate::ir::SourceRange>,
    builder: &mut BlockBuilder,
) {
    match pat {
        BindingPattern::BindingIdentifier(id) => {
            builder.push_stmt(Stmt::Let {
                var: id.name.to_string(),
                rhs,
                span,
            });
        }
        BindingPattern::ArrayPattern(arr) => {
            let temp = format!("__arr_{}", arr.span.start);
            builder.push_stmt(Stmt::Let {
                var: temp.clone(),
                rhs,
                span,
            });
            builder.push_stmt(iterate(&temp, span));
            for (i, elem) in arr.elements.iter().enumerate() {
                let Some(elem) = elem else { continue };
                let elem_rhs = Expr::IndexAccess {
                    arr: Box::new(Expr::Var(temp.clone())),
                    idx: Box::new(Expr::Lit(Prim::Int(i as i32))),
                };
                // Each sub-pattern sits somewhere; passing `None` here made a
                // default's side effects report no line at all (#131).
                let elem_span = builder.span_at(elem.span().start).or(span);
                lower_binding_pattern(elem, elem_rhs, elem_span, builder);
            }
            // `const [a, ...rest] = xs`: `rest` is a new array holding what
            // `xs` holds ([`rest_copy`], #295). Leaving it unbound loses
            // forwarded setters.
            if let Some(rest) = &arr.rest {
                let rest_span = builder.span_at(rest.span.start).or(span);
                let copy = rest_copy(Expr::Var(temp.clone()), true, builder);
                lower_binding_pattern(&rest.argument, copy, rest_span, builder);
            }
            // A step may read what the code of a nested pattern or a default
            // before it wrote (#530).
            let binds_names = arr
                .elements
                .iter()
                .flatten()
                .all(|e| matches!(e, BindingPattern::BindingIdentifier(_)));
            if !binds_names {
                builder.push_stmt(iterate(&temp, span));
            }
        }
        BindingPattern::ObjectPattern(obj) => {
            let temp = format!("__obj_{}", obj.span.start);
            builder.push_stmt(Stmt::Let {
                var: temp.clone(),
                rhs,
                span,
            });
            for prop in &obj.properties {
                let obj = Box::new(Expr::Var(temp.clone()));
                let field_rhs = match property_name(&prop.key) {
                    Some(field) => Expr::FieldAccess { obj, field },
                    // `const { [k]: v } = o` binds `v` to `o[k]`: the key
                    // expression runs, and the member it names is read
                    // when its value names one (#76).
                    None => match prop.key.as_expression() {
                        Some(e) => Expr::IndexAccess {
                            arr: obj,
                            idx: Box::new(lower_expr(e, builder)),
                        },
                        None => Expr::SummaryVal(crate::ir::expr::SummaryValue::Top),
                    },
                };
                let prop_span = builder.span_at(prop.span.start).or(span);
                lower_binding_pattern(&prop.value, field_rhs, prop_span, builder);
            }
            // Rest element `{ a, ...rest }`: a new object spreading the
            // source ([`rest_copy`], #295) — every field it may hold, with
            // its value, and a reference of its own at every render. Dropping
            // it unbinds `props` in wrapper components (`({...props}) => <X
            // {...props}/>`) and loses forwarded setters (TODO.md F4).
            if let Some(rest) = &obj.rest {
                let rest_span = builder.span_at(rest.span.start).or(span);
                let copy = rest_copy(Expr::Var(temp.clone()), false, builder);
                lower_binding_pattern(&rest.argument, copy, rest_span, builder);
            }
        }
        // `{ cb = () => setX(1) }`: the source is read into a temp, which
        // the default replaces when it is `undefined` (#256); the pattern
        // binds the temp.
        BindingPattern::AssignmentPattern(ap) => {
            let default_span = builder.span_at(ap.right.span().start).or(span);
            let temp = format!("__dflt_{}", ap.span.start);
            builder.push_stmt(Stmt::Let {
                var: temp.clone(),
                rhs,
                span,
            });
            lower_default(&temp, &ap.right, true, builder);
            lower_binding_pattern(&ap.left, Expr::Var(temp), span.or(default_span), builder);
        }
    }
}

/// Emit Let stmts for every formal parameter; destructured params get temp name `__pN`.
/// Returns param names for `FnLit.params`.
///
/// A rest parameter (`(a, ...fs)`) is no positional parameter: it is bound
/// to a new array of the arguments from its position on
/// ([`Expr::Arguments`], #324), destructured like any other parameter when
/// it is a pattern (`(...[f, g])`). A non-arrow function whose parameters or
/// body read `arguments` (`own_arguments`) binds it first, to the array of
/// every argument: an arrow reads its enclosing function's. `own_arguments`
/// is the body of a function that binds its own, `None` for an arrow.
///
/// `forward_ref`: React calls the function as `forwardRef`'s render (#64),
/// `render(props, ref)`, whatever the element's argument list: the second
/// parameter is bound to the element's `ref`, `null` when it is `undefined`
/// (react-dom 19.3.1 `coerceRef`), before its own default — which therefore
/// never applies. The props the render receives lack `ref`: the element's
/// is read from the member a child's props keep it under
/// ([`crate::ir::expr::FORWARDED_REF_KEY`]), where `props.ref` is absent.
pub(super) fn inject_param_preamble(
    params: &FormalParameters,
    own_arguments: Option<&FunctionBody>,
    forward_ref: bool,
    builder: &mut BlockBuilder,
) -> Vec<String> {
    if let Some(body) = own_arguments
        && super::body_scan::reads_arguments(params, body)
    {
        let rhs = Expr::Arguments {
            id: builder.next_expr_id(),
            from: 0,
        };
        builder.push_stmt(Stmt::Let {
            var: "arguments".to_string(),
            rhs,
            span: None,
        });
    }
    let mut names = Vec::new();
    for (i, p) in params.items.iter().enumerate() {
        let name = match &p.pattern {
            BindingPattern::BindingIdentifier(id) => id.name.to_string(),
            _ => format!("__p{}", i),
        };
        names.push(name.clone());
        if forward_ref && i == 1 {
            // At the parameter, like any statement: a row about the read is
            // located, and no relation keyed by position confuses it with
            // another body's.
            let span = builder.span_at(p.span.start);
            builder.push_stmt(Stmt::Let {
                var: name.clone(),
                rhs: Expr::FieldAccess {
                    obj: Box::new(Expr::Var(names[0].clone())),
                    field: crate::ir::expr::FORWARDED_REF_KEY.to_string(),
                },
                span,
            });
            lower_default_with(&name, span, true, builder, |_| Expr::Lit(Prim::Null));
        }
        if let Some(init) = p.initializer.as_deref() {
            lower_default(&name, init, true, builder);
        }
        if !matches!(p.pattern, BindingPattern::BindingIdentifier(_)) {
            lower_binding_pattern(&p.pattern, Expr::Var(name), None, builder);
        }
    }
    if let Some(rest) = &params.rest {
        let rhs = Expr::Arguments {
            id: builder.next_expr_id(),
            from: params.items.len(),
        };
        let pattern = &rest.rest.argument;
        match pattern {
            BindingPattern::BindingIdentifier(id) => builder.push_stmt(Stmt::Let {
                var: id.name.to_string(),
                rhs,
                span: None,
            }),
            _ => {
                let temp = format!("__p{}", params.items.len());
                builder.push_stmt(Stmt::Let {
                    var: temp.clone(),
                    rhs,
                    span: None,
                });
                lower_binding_pattern(pattern, Expr::Var(temp), None, builder);
            }
        }
    }
    names
}

/// `source = init` evaluates `init` when the name `source` is `undefined`:
/// lowered under that test, so its reads and its writes stay where they run
/// — a setter call, a reassignment of an earlier parameter. One lowering for
/// a parameter's default (#251) and a destructuring default (`const { f = g }
/// = o`, #76), `source` then a temp holding the member the pattern reads.
///
/// `store`: the default's value is assigned to `source`, which then is the
/// member or the default (#256); the solver drops the side of the test no
/// value of `source` takes (#255). A parameter's default is stored too, as
/// JavaScript does: what the parameter holds is its argument or its default,
/// for every reader of the body (a call that omits the argument, or passes
/// `undefined`). A deps argument naming it is still the parameter
/// ([`must_param`](crate::ir::bindings::must_param)).
pub(super) fn lower_default(
    source: &str,
    init: &Expression,
    store: bool,
    builder: &mut BlockBuilder,
) {
    let span = builder.span_at(init.span().start);
    lower_default_with(source, span, store, builder, |b| lower_expr(init, b));
}

/// [`lower_default`] with the default's value lowered by `value`, in the
/// block that runs it.
fn lower_default_with(
    source: &str,
    span: Option<crate::ir::SourceRange>,
    store: bool,
    builder: &mut BlockBuilder,
    value: impl FnOnce(&mut BlockBuilder) -> Expr,
) {
    let then_ = builder.new_block();
    let join = builder.new_block();
    let test = builder.seal_with(Terminator::Branch {
        cond: Expr::BinOp {
            op: crate::ir::expr::BinOp::Eq,
            lhs: Box::new(Expr::Var(source.to_string())),
            rhs: Box::new(Expr::Lit(Prim::Unit)),
        },
        then_,
        else_: join,
        span,
        chain_link: false,
    });
    builder.add_edge(test, then_, EdgeKind::IfTrue);
    builder.add_edge(test, join, EdgeKind::IfFalse);
    builder.start_block(then_);
    let value = value(builder);
    builder.push_stmt(match store {
        true => Stmt::Assign {
            var: source.to_string(),
            rhs: value,
            span,
        },
        false => Stmt::ExprStmt(value, span),
    });
    if !builder.is_terminated() {
        let end = builder.seal_with(Terminator::Jump(join));
        builder.add_edge(end, join, EdgeKind::Unconditional);
    }
    builder.start_block(join);
}

/// The default of each formal parameter written `name = default`, aligned
/// with the names [`inject_param_preamble`] returns: what an omitted argument
/// stands for (#230). Lowered on its own, so `None` when lowering it emits a
/// statement or a block (a call's temp, a short-circuit): the default is then
/// no single expression. `None` too for a parameter with no default.
pub(super) fn param_defaults(params: &FormalParameters, ctx: &LowerCtx) -> Vec<Option<Expr>> {
    params
        .items
        .iter()
        .map(|p| {
            let init = p.initializer.as_deref()?;
            let mut builder = BlockBuilder::new(ctx);
            builder.start_block(0);
            let default = lower_expr(init, &mut builder);
            (builder.current_stmts.is_empty() && builder.blocks.is_empty()).then_some(default)
        })
        .collect()
}

/// The arguments of a call the module scope makes once (#342), each as what a
/// body reading it at a render may take for it: a primitive literal, or a
/// name and a member chain off one, as written; anything else is ⊤ — an
/// allocation the call made once is not one a render makes again. `None`
/// when a spread hides which parameter takes what.
pub(super) fn module_args(args: &[Argument], ctx: &LowerCtx) -> Option<Vec<Expr>> {
    fn read(e: &Expr) -> bool {
        match e.peel_ts() {
            Expr::Lit(_) | Expr::Var(_) => true,
            Expr::FieldAccess { obj, .. } => read(obj),
            _ => false,
        }
    }
    args.iter()
        .map(|arg| {
            let arg = arg.as_expression()?;
            let mut builder = BlockBuilder::new(ctx);
            builder.start_block(0);
            let value = lower_expr(arg, &mut builder);
            let plain = builder.current_stmts.is_empty() && builder.blocks.is_empty();
            Some(match plain && read(&value) {
                true => value,
                false => Expr::SummaryVal(SummaryValue::Top),
            })
        })
        .collect()
}

/// What a call of a function evaluates to, which its kind decides (#317).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FnKind {
    /// The call evaluates to what the body returns.
    Plain,
    /// `async`: the call runs the body up to its first `await` and evaluates
    /// to a new promise, which the body's `return` settles.
    Async,
    /// `function*`, `async function*`: the call evaluates to a new iterator
    /// and runs nothing; the body runs as far as the consumer drives it.
    Generator,
}

impl FnKind {
    pub fn of(is_async: bool, generator: bool) -> Self {
        match (is_async, generator) {
            (_, true) => FnKind::Generator,
            (true, false) => FnKind::Async,
            (false, false) => FnKind::Plain,
        }
    }
}

/// The iteration of what `var` holds, where the language iterates it with
/// no expression of its own: a `for…of`, an array pattern (#530).
pub(super) fn iterate(var: &str, span: Option<crate::ir::SourceRange>) -> Stmt {
    implicit(crate::ir::expr::UnaryOp::Iterate, var, span)
}

fn implicit(op: crate::ir::expr::UnaryOp, var: &str, span: Option<crate::ir::SourceRange>) -> Stmt {
    let arg = Box::new(Expr::Var(var.to_string()));
    Stmt::ExprStmt(Expr::UnaryOp { op, arg }, span)
}

/// `value` handed to code the analysis does not see, which hands back a
/// value it does not know: the call of an unknown function with `value` as
/// its argument, so every setter or closure it holds escapes (#254). What a
/// `yield` or a `return` gives a generator's consumer, what a `return` gives
/// an async function's awaiter, and what an `await` makes of its operand —
/// the analysis models no promise and no iterator (#317). The value handed
/// back is anything, a new object included: an awaited value may be new at
/// any render.
pub(super) fn handed_out(id: ExprId, value: Expr) -> Expr {
    Expr::Call {
        id,
        fn_: Box::new(Expr::SummaryVal(SummaryValue::Top)),
        args: vec![value],
    }
}

/// Seal `cfg`, a body of `kind`, so each `return` hands the caller what the
/// call evaluates to (#317): for an async function or a generator, one new
/// object the analysis does not model (a promise, an iterator), the returned
/// value handed out to the code that consumes it.
fn hand_back(mut cfg: CFG, kind: FnKind, ctx: &LowerCtx) -> CFG {
    if kind == FnKind::Plain {
        return cfg;
    }
    let id = ctx.ids.next();
    for block in cfg.blocks.values_mut() {
        let Terminator::Return(value, span) = &mut block.term else {
            continue;
        };
        let made = Expr::New {
            id,
            fn_: Box::new(Expr::SummaryVal(SummaryValue::Top)),
            args: vec![],
            ctor: None,
            on_this: false,
        };
        let value = std::mem::replace(value, made);
        if !matches!(value, Expr::Lit(_)) {
            block.stmts.push(Stmt::ExprStmt(
                handed_out(ctx.ids.next_call(), value),
                *span,
            ));
        }
    }
    cfg
}

/// Build a function body CFG with param destructuring preamble. `arrow`: the
/// function binds no `arguments` of its own.
pub fn build_fn_body_cfg(
    params: &FormalParameters,
    body: &FunctionBody,
    kind: FnKind,
    arrow: bool,
    ctx: &LowerCtx,
) -> (Vec<String>, CFG) {
    build_body_cfg(params, body, kind, arrow, false, &ctx.nested(arrow))
}

/// How a top-level function's body is lowered ([`build_candidate_cfg`]).
#[derive(Debug, Clone, Copy)]
pub(super) struct BodyShape {
    /// A concise arrow (`x => expr`).
    pub expression: bool,
    /// An arrow, which binds no `arguments` or `this` of its own.
    pub arrow: bool,
    /// What a call of it evaluates to.
    pub kind: FnKind,
    /// React calls it as `forwardRef`'s render ([`inject_param_preamble`]).
    pub forward_ref: bool,
}

/// A detector's function ([`Candidate`](super::Candidate)) lowered to its
/// CFG.
pub(super) fn build_candidate_cfg(
    params: &FormalParameters,
    body: &FunctionBody,
    shape: BodyShape,
    ctx: &LowerCtx,
) -> (Vec<String>, CFG) {
    let BodyShape {
        expression,
        arrow,
        kind,
        forward_ref,
    } = shape;
    match expression {
        true => expr_body_cfg(params, body, kind, forward_ref, &ctx.nested(true)),
        false => build_body_cfg(params, body, kind, arrow, forward_ref, &ctx.nested(arrow)),
    }
}

/// [`build_fn_body_cfg`] for a class's instance method or accessor (#335):
/// `this` is the instance, which `ctx` ([`LowerCtx::member`]) says.
pub(super) fn build_member_body_cfg(
    params: &FormalParameters,
    body: &FunctionBody,
    kind: FnKind,
    ctx: &LowerCtx,
) -> (Vec<String>, CFG) {
    build_body_cfg(params, body, kind, false, false, ctx)
}

/// A function body under `ctx`. A non-arrow function binds its own
/// `arguments`, and its own `this` when `ctx` says the call binds it
/// ([`ThisScope::Receiver`], #338): the first statement, when the
/// parameters or the body read it, binds [`THIS`] to the call's
/// [`RECEIVER`], before any parameter default reads it.
///
/// [`THIS`]: crate::ir::expr::THIS
/// [`RECEIVER`]: crate::ir::expr::RECEIVER
fn build_body_cfg(
    params: &FormalParameters,
    body: &FunctionBody,
    kind: FnKind,
    arrow: bool,
    forward_ref: bool,
    ctx: &LowerCtx,
) -> (Vec<String>, CFG) {
    let mut builder = BlockBuilder::new(ctx);
    builder.start_block(0);
    if !arrow && ctx.this == ThisScope::Receiver && super::body_scan::reads_this(params, body) {
        builder.push_stmt(Stmt::Let {
            var: crate::ir::expr::THIS.to_string(),
            rhs: Expr::Var(crate::ir::expr::RECEIVER.to_string()),
            span: None,
        });
    }
    let param_names =
        inject_param_preamble(params, (!arrow).then_some(body), forward_ref, &mut builder);
    if kind == FnKind::Generator {
        builder.may_stop();
    }
    lower_stmts(&body.statements, &mut builder);
    let mut cfg = hand_back(builder.into_cfg(0), kind, ctx);
    cfg.constructs = !arrow && kind == FnKind::Plain;
    (param_names, cfg)
}

/// The construction body of a class (#335), under `ctx`
/// ([`LowerCtx::member`] with the class's [`CtorScope`]): `this` is the
/// object the `new` hands it ([`NEW_INSTANCE`]); the instance methods and
/// accessors are written on it (`methods`), so each captures `this` as an
/// arrow captures a name, and a parent's constructor that calls one runs
/// it; a base class then initializes its fields, a derived one does so
/// when its `super(…)` returns; then the constructor's statements run, and
/// the body returns `this`, or what a `return` of the constructor names
/// when that is an object ([`lower_ctor_return`]). A derived class without
/// a constructor hands every argument to `super`, as the language's
/// implicit one does.
///
/// [`NEW_INSTANCE`]: crate::ir::expr::NEW_INSTANCE
pub(super) fn build_construct_cfg(
    ctor: Option<&Function>,
    methods: Vec<Stmt>,
    ctx: &LowerCtx,
) -> (Vec<String>, CFG) {
    use crate::ir::expr::{NEW_INSTANCE, THIS};
    let mut builder = BlockBuilder::new(ctx);
    builder.start_block(0);
    let body = ctor.and_then(|f| f.body.as_deref());
    let params = match (ctor, body) {
        (Some(f), Some(body)) => inject_param_preamble(&f.params, Some(body), false, &mut builder),
        _ => Vec::new(),
    };
    builder.push_stmt(Stmt::Let {
        var: THIS.to_string(),
        rhs: Expr::Var(NEW_INSTANCE.to_string()),
        span: None,
    });
    for m in methods {
        builder.push_stmt(m);
    }
    let derived = ctx.ctor.as_ref().is_some_and(|s| s.parent.is_some());
    if !derived {
        init_instance(None, &mut builder);
    }
    match body {
        Some(body) => lower_stmts(&body.statements, &mut builder),
        None if derived => {
            let id = builder.next_expr_id();
            let all = Expr::Spread(Box::new(Expr::Arguments { id, from: 0 }));
            super_call(vec![all], None, &mut builder);
        }
        None => {}
    }
    if !builder.is_terminated() {
        builder.seal_with(Terminator::Return(Expr::Var(THIS.to_string()), None));
    }
    (params, builder.into_cfg(0))
}

/// The body that initializes a class's instance fields on `this`, in order
/// (#335): `fields` are each field's member and initializer, `None` for a
/// field declared without one, which holds `undefined`.
pub(super) fn build_fields_cfg(
    fields: &[(
        crate::ir::stmt::MemberKey,
        Option<&Expression>,
        oxc_span::Span,
    )],
    ctx: &LowerCtx,
) -> CFG {
    use crate::ir::expr::THIS;
    let mut builder = BlockBuilder::new(ctx);
    builder.start_block(0);
    for (key, init, span) in fields {
        let rhs = match init {
            Some(e) => lower_expr(e, &mut builder),
            None => Expr::Lit(Prim::Unit),
        };
        let span = builder.span_at(span.start);
        builder.push_stmt(Stmt::MemberWrite {
            id: builder.next_call_id(),
            obj: Expr::Var(THIS.to_string()),
            key: key.clone(),
            rhs,
            span,
        });
    }
    builder.into_cfg(0)
}

/// `super(args)` in a constructor (#335): the parent's construction runs on
/// `this`, which then holds what it returns, and the class's own fields are
/// initialized. The expression's value is `this`.
pub(super) fn super_call(
    args: Vec<Expr>,
    span: Option<crate::ir::SourceRange>,
    builder: &mut BlockBuilder,
) -> Expr {
    use crate::ir::expr::THIS;
    let parent = builder
        .ctx
        .ctor
        .as_ref()
        .and_then(|s| s.parent.clone())
        .unwrap_or(Expr::SummaryVal(SummaryValue::Top));
    let id = builder.next_expr_id();
    builder.push_stmt(Stmt::Assign {
        var: THIS.to_string(),
        rhs: Expr::New {
            id,
            fn_: Box::new(parent),
            args,
            ctor: None,
            on_this: true,
        },
        span,
    });
    init_instance(span, builder);
    Expr::Var(THIS.to_string())
}

/// Initialize the instance `this` holds, as the class's constructor does
/// first, or when its `super(…)` returns: each parameter TypeScript
/// declares as a property is written on it, then the fields are.
fn init_instance(span: Option<crate::ir::SourceRange>, builder: &mut BlockBuilder) {
    use crate::ir::expr::THIS;
    let Some(scope) = builder.ctx.ctor.clone() else {
        return;
    };
    for name in &scope.properties {
        builder.push_stmt(Stmt::MemberWrite {
            id: builder.next_call_id(),
            obj: Expr::Var(THIS.to_string()),
            key: crate::ir::stmt::MemberKey::Field(name.clone()),
            rhs: Expr::Var(name.clone()),
            span,
        });
    }
    if let Some(fields) = &scope.fields {
        builder.push_stmt(Stmt::ExprStmt(fields.clone(), span));
    }
}

/// `return e;` in a constructor (#335): `new` evaluates to `e` when it is an
/// object, to `this` otherwise — a choice the analysis does not make, so
/// both are returned. A bare `return;` returns `this`.
fn lower_ctor_return(ret: &ReturnStatement, builder: &mut BlockBuilder) {
    use crate::ir::expr::THIS;
    let span = builder.span_at(ret.span.start);
    let Some(arg) = &ret.argument else {
        builder.seal_with(Terminator::Return(Expr::Var(THIS.to_string()), span));
        return;
    };
    let value = lower_expr(arg, builder);
    if builder.is_terminated() {
        return;
    }
    let returned = match value {
        Expr::Var(v) => v,
        value => {
            let tmp = builder.temp_at("__ret", arg.span());
            builder.push_stmt(Stmt::Let {
                var: tmp.clone(),
                rhs: value,
                span,
            });
            tmp
        }
    };
    let other = builder.new_block();
    let itself = builder.new_block();
    let from = builder.seal_with(Terminator::Branch {
        cond: Expr::SummaryVal(SummaryValue::Top),
        then_: other,
        else_: itself,
        span: None,
        chain_link: false,
    });
    builder.add_edge(from, other, EdgeKind::IfTrue);
    builder.add_edge(from, itself, EdgeKind::IfFalse);
    builder.start_block(other);
    builder.seal_with(Terminator::Return(Expr::Var(returned), span));
    builder.start_block(itself);
    builder.seal_with(Terminator::Return(Expr::Var(THIS.to_string()), span));
}

/// Like [`build_fn_body_cfg`] for concise arrow bodies (`x => expr`), which
/// no generator has.
pub fn build_expr_fn_body_cfg(
    params: &FormalParameters,
    body: &FunctionBody,
    kind: FnKind,
    ctx: &LowerCtx,
) -> (Vec<String>, CFG) {
    expr_body_cfg(params, body, kind, false, &ctx.nested(true))
}

/// A concise arrow's body under `ctx`.
fn expr_body_cfg(
    params: &FormalParameters,
    body: &FunctionBody,
    kind: FnKind,
    forward_ref: bool,
    ctx: &LowerCtx,
) -> (Vec<String>, CFG) {
    let mut builder = BlockBuilder::new(ctx);
    builder.start_block(0);
    let param_names = inject_param_preamble(params, None, forward_ref, &mut builder);
    if let Some(Statement::ExpressionStatement(es)) = body.statements.first() {
        let expr = lower_expr(&es.expression, &mut builder);
        if !builder.is_terminated() {
            builder.seal_with(Terminator::Return(expr, builder.span_at(es.span.start)));
        }
    }
    let mut cfg = hand_back(builder.into_cfg(0), kind, ctx);
    cfg.constructs = false;
    (param_names, cfg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxc_allocator::Allocator;
    use oxc_parser::{ParseOptions, Parser};
    use oxc_span::SourceType;

    fn cfg_of(body: &str) -> CFG {
        let src = format!("function f() {{ {body} }}");
        let alloc = Allocator::default();
        let ret = Parser::new(&alloc, &src, SourceType::tsx())
            .with_options(ParseOptions::default())
            .parse();
        assert!(
            ret.diagnostics.is_empty(),
            "parse errors: {:?}",
            ret.diagnostics
        );
        ret.program
            .body
            .iter()
            .find_map(|s| match s {
                Statement::FunctionDeclaration(f) => {
                    f.body.as_ref().map(|b| build_cfg(b, &LowerCtx::empty()))
                }
                _ => None,
            })
            .expect("function body")
    }

    fn entry_lets(cfg: &CFG) -> Vec<String> {
        cfg.blocks
            .get(&cfg.entry)
            .unwrap()
            .stmts
            .iter()
            .filter_map(|s| match s {
                Stmt::Let { var, .. } => Some(var.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn array_pattern_binds_its_rest() {
        // Symmetric with the object pattern: leaving `rest` unbound loses the
        // setters a wrapper forwards through it.
        let cfg = cfg_of("const [a, ...rest] = xs;");
        let bound = entry_lets(&cfg);
        assert!(
            bound.iter().any(|v| v == "rest"),
            "`rest` must be bound, got {bound:?}"
        );
    }

    /// A rest element is a new object or array spreading the source, not the
    /// source itself: `rest` is a different reference at every evaluation
    /// (#295).
    #[test]
    fn a_rest_element_binds_a_fresh_copy_of_its_source() {
        for (body, array) in [
            ("const { a, ...rest } = o;", false),
            ("const [a, ...rest] = xs;", true),
        ] {
            let cfg = cfg_of(body);
            let rhs = cfg.blocks[&cfg.entry]
                .stmts
                .iter()
                .find_map(|s| match s {
                    Stmt::Let { var, rhs, .. } if var == "rest" => Some(rhs.clone()),
                    _ => None,
                })
                .expect("`rest` is bound");
            match (rhs, array) {
                (Expr::ObjectLit { fields, .. }, false) => {
                    assert!(
                        matches!(fields.as_slice(), [(k, Expr::Var(_))] if k.starts_with(crate::ir::expr::SPREAD_KEY_PREFIX)),
                        "{fields:?}"
                    );
                }
                (
                    Expr::ArrayLit {
                        elems, spread_at, ..
                    },
                    true,
                ) => {
                    assert!(matches!(elems.as_slice(), [Expr::Var(_)]), "{elems:?}");
                    assert_eq!(spread_at, vec![0]);
                }
                (other, _) => panic!("{body}: `rest` bound to {other:?}"),
            }
        }
    }

    #[test]
    fn computed_key_pattern_binds_and_keeps_the_key_read() {
        // `const { [k]: v } = o` skipped the property entirely, unbinding `v`
        // and taking the read of `k` with it.
        let cfg = cfg_of("const { [k]: v } = o;");
        let bound = entry_lets(&cfg);
        assert!(
            bound.iter().any(|b| b == "v"),
            "`v` must be bound, got {bound:?}"
        );
        assert!(
            crate::ir::free_vars::compute_free_vars(&cfg).contains("k"),
            "the computed key's read must survive"
        );
    }

    #[test]
    fn pattern_default_keeps_its_reads() {
        let cfg = cfg_of("const { a = fallback } = o;");
        assert!(
            crate::ir::free_vars::compute_free_vars(&cfg).contains("fallback"),
            "a default expression still runs, its reads must survive"
        );
    }

    /// The block whose statements call `name`.
    fn block_calling(cfg: &CFG, name: &str) -> BlockId {
        cfg.blocks
            .values()
            .find(|b| {
                b.stmts.iter().any(|s| {
                    matches!(s, Stmt::ExprStmt(Expr::Call { fn_, .. }, _)
                        if matches!(&**fn_, Expr::Var(v) if v == name))
                })
            })
            .unwrap_or_else(|| panic!("no block calls {name}(): {:?}", cfg.blocks))
            .id
    }

    fn preds(cfg: &CFG, to: BlockId) -> usize {
        cfg.edges.iter().filter(|e| e.to == to).count()
    }

    /// Blocks a jump can reach from `from`, following edges.
    fn reaches(cfg: &CFG, from: BlockId, to: BlockId) -> bool {
        let mut seen = vec![from];
        let mut i = 0;
        while i < seen.len() {
            let b = seen[i];
            i += 1;
            if b == to {
                return true;
            }
            for e in cfg.edges.iter().filter(|e| e.from == b) {
                if !seen.contains(&e.to) {
                    seen.push(e.to);
                }
            }
        }
        false
    }

    /// A `break` used to seal `Unreachable` with no outgoing edge, so the loop
    /// exit was reached only by the failing test. The path through the break
    /// has to be there or the exit env misses everything the loop wrote before
    /// leaving early — an under-approximation, the forbidden direction.
    #[test]
    fn break_reaches_the_loop_exit() {
        let cfg = cfg_of("while (c) { if (x) { break; } g(); } h();");
        let after = block_calling(&cfg, "h");
        assert_eq!(
            preds(&cfg, after),
            2,
            "the loop exit needs the false-test edge and the break edge: {:?}",
            cfg.edges
        );
        // The break block jumps out rather than terminating the analysis.
        assert!(
            cfg.blocks
                .values()
                .filter(|b| matches!(b.term, Terminator::Jump(t) if t == after))
                .count()
                >= 1
        );
    }

    #[test]
    fn continue_reaches_the_loop_header() {
        // (source, the block `continue` must be able to reach again)
        for body in [
            "while (c) { if (x) { continue; } g(); }",
            "for (let i = 0; i < n; i++) { if (x) { continue; } g(); }",
            "for (const v of xs) { if (x) { continue; } g(); }",
            "do { if (x) { continue; } g(); } while (c);",
        ] {
            let cfg = cfg_of(body);
            let body_block = block_calling(&cfg, "g");
            // Every `continue` target loops back around to the body, so the
            // continue block must still reach the body it skipped the rest of.
            let jumpers: Vec<BlockId> = cfg
                .blocks
                .values()
                .filter(|b| b.stmts.is_empty() && matches!(b.term, Terminator::Jump(_)))
                .map(|b| b.id)
                .collect();
            assert!(
                jumpers.iter().any(|&j| reaches(&cfg, j, body_block)),
                "`{body}`: no continue edge back into the loop: {:?}",
                cfg.edges
            );
        }
    }

    /// `break` inside a `switch` leaves the switch, not the enclosing loop —
    /// and a *guarded* one now does too. The old special case only recognised
    /// a bare `break` at the top of a consequent.
    #[test]
    fn guarded_break_in_a_switch_reaches_the_switch_exit() {
        let cfg = cfg_of("while (c) { switch (k) { case 1: if (x) { break; } g(); } h(); }");
        let after_switch = block_calling(&cfg, "h");
        assert_eq!(
            preds(&cfg, after_switch),
            3,
            "the switch exit needs the no-case-matched edge, the guarded break \
             and the fall-through past `g()`: {:?}",
            cfg.edges
        );
    }

    /// A switch none of whose cases falls out still reaches what follows it:
    /// no case has to match.
    #[test]
    fn switch_exit_is_reachable_when_every_case_leaves() {
        let cfg = cfg_of("while (c) { switch (k) { case 1: continue; } g(); }");
        let after_switch = block_calling(&cfg, "g");
        assert_eq!(
            preds(&cfg, after_switch),
            1,
            "the no-case-matched edge is the only way here, and it must exist: {:?}",
            cfg.edges
        );
    }

    /// Which case runs depends on the discriminant: each case's dispatch tests
    /// it, so whatever reads the branch conditions (a mount guard) sees it. A
    /// `default` has no test and stays opaque.
    #[test]
    fn a_switch_dispatch_tests_the_discriminant() {
        let cfg = cfg_of("switch (s.type) { case \"a\": f(); break; default: g(); }");
        let conds: Vec<&Expr> = cfg
            .blocks
            .values()
            .filter_map(|b| match &b.term {
                Terminator::Branch { cond, .. } => Some(cond),
                _ => None,
            })
            .collect();
        assert_eq!(conds.len(), 2, "{conds:?}");
        let disc = cfg
            .blocks
            .values()
            .flat_map(|b| &b.stmts)
            .find_map(|s| match s {
                Stmt::Let {
                    var,
                    rhs: Expr::FieldAccess { field, .. },
                    ..
                } if field == "type" => Some(var.clone()),
                _ => None,
            })
            .expect("the discriminant is bound once");
        assert!(conds.iter().any(|c| matches!(c,
            Expr::BinOp { lhs, .. } if matches!(lhs.as_ref(), Expr::Var(v) if *v == disc))));
        assert!(
            conds
                .iter()
                .any(|c| matches!(c, Expr::SummaryVal(SummaryValue::Top)))
        );
    }

    /// A class body is code. It used to land in `lower_stmt`'s empty arm, so
    /// `class X { m() { setC(1) } }` read as a body that never calls `setC` —
    /// a path the fixpoint never explores.
    #[test]
    fn a_class_body_keeps_its_method_code() {
        let cfg = cfg_of("class X { m() { setC(1); } handle = () => setD(2); }");
        let free = crate::ir::free_vars::compute_free_vars(&cfg);
        assert!(
            free.contains("setC"),
            "the method body's capture must survive: {free:?}"
        );
        assert!(
            free.contains("setD"),
            "an arrow-bound field's capture must survive: {free:?}"
        );
        assert!(
            entry_lets(&cfg).iter().any(|v| v == "X"),
            "the class name must still be bound"
        );
    }

    /// A `static { … }` block and a computed member name both run where the
    /// class is defined.
    #[test]
    fn a_class_keeps_its_static_block_and_computed_key_reads() {
        let cfg = cfg_of("class X { static { init(); } [key]() {} }");
        let free = crate::ir::free_vars::compute_free_vars(&cfg);
        assert!(
            free.contains("init"),
            "the static block runs, its reads must survive: {free:?}"
        );
        assert!(
            free.contains("key"),
            "a computed member name is an expression that runs: {free:?}"
        );
    }

    /// Every case is lowered, not just the ones before the first `break`.
    /// Chaining the consequents into one block let the `break` of `case 1` seal
    /// the chain, so `case 2` never entered the CFG at all — an
    /// under-approximation the run then published a `verified:` assurance over.
    #[test]
    fn a_break_does_not_drop_the_cases_after_it() {
        let cfg = cfg_of("switch (k) { case 1: f(); break; case 2: g(); break; case 3: h(); }");
        for name in ["f", "g", "h"] {
            block_calling(&cfg, name); // panics if the case was dropped
        }
    }

    /// A case is reachable without the ones before it: which case matches is
    /// not decided by running the earlier consequents.
    #[test]
    fn a_later_case_is_reachable_without_the_earlier_ones() {
        let cfg = cfg_of("switch (k) { case 1: f(); break; case 2: g(); break; }");
        let first = block_calling(&cfg, "f");
        let second = block_calling(&cfg, "g");
        assert!(
            !reaches(&cfg, first, second),
            "`case 1` breaks, it must not reach `case 2`: {:?}",
            cfg.edges
        );
        assert!(
            reaches(&cfg, cfg.entry, second),
            "`case 2` must be reachable from the entry: {:?}",
            cfg.edges
        );
    }

    /// A case that runs off its end falls through to the next one, as
    /// JavaScript does.
    #[test]
    fn a_case_without_a_break_falls_through_to_the_next() {
        let cfg = cfg_of("switch (k) { case 1: f(); case 2: g(); }");
        assert!(
            reaches(&cfg, block_calling(&cfg, "f"), block_calling(&cfg, "g")),
            "`case 1` has no `break`, it must fall into `case 2`: {:?}",
            cfg.edges
        );
    }

    /// `continue` skips a `switch` and reaches the loop, by a back edge: the
    /// fixpoint widens only on those.
    #[test]
    fn continue_inside_a_switch_targets_the_loop() {
        let cfg = cfg_of("while (c) { switch (k) { case 1: continue; } g(); }");
        let back: Vec<_> = cfg
            .edges
            .iter()
            .filter(|e| matches!(e.kind, EdgeKind::Back))
            .collect();
        // The loop's own back edge and the `continue`'s, both to the header.
        assert_eq!(back.len(), 2, "{:?}", cfg.edges);
        assert_eq!(back[0].to, back[1].to, "{:?}", cfg.edges);
        assert_ne!(back[0].from, back[1].from, "{:?}", cfg.edges);
    }

    /// A labeled `break` leaves the loop it names, not the innermost one: it
    /// jumps past `g()`, which the inner loop's own exit falls into.
    #[test]
    fn labeled_break_targets_the_named_loop() {
        let cfg = cfg_of("outer: while (a) { while (b) { break outer; } g(); } h();");
        let outer_exit = block_calling(&cfg, "h");
        assert_eq!(
            preds(&cfg, outer_exit),
            2,
            "the outer exit needs its own false-test edge and the labeled break: {:?}",
            cfg.edges
        );
        let inner_exit = block_calling(&cfg, "g");
        assert_eq!(
            preds(&cfg, inner_exit),
            1,
            "the labeled break must not land in the inner loop's exit"
        );
    }

    /// A body that falls off the end returns `undefined`. Sealing it
    /// `Unreachable` made the splice believe control never came back, which
    /// severed the caller from its own exit (see `tests/cfg_exit_integrity.rs`).
    #[test]
    fn fall_through_tail_returns_undefined() {
        let cfg = cfg_of("doSomething();");
        assert!(
            matches!(
                cfg.blocks.get(&cfg.entry).map(|b| &b.term),
                Some(Terminator::Return(Expr::Lit(Prim::Unit), _))
            ),
            "got {:?}",
            cfg.blocks.get(&cfg.entry).map(|b| &b.term)
        );
    }

    /// `Unreachable` is reserved for control that does not continue. A `throw`
    /// is the case that must keep it: wiring it into a caller's join block
    /// invents a path reaching the exit without the callee's hooks.
    #[test]
    fn throw_stays_unreachable() {
        let cfg = cfg_of("throw new Error(\"x\");");
        assert!(matches!(
            cfg.blocks.get(&cfg.entry).map(|b| &b.term),
            Some(Terminator::Unreachable)
        ));
    }

    /// An `if`/`else` whose branches both return leaves the join block with no
    /// predecessor — it exists in `blocks` but cannot execute, so anything
    /// quantifying over exits must exclude it.
    #[test]
    fn reachable_blocks_excludes_an_orphaned_join() {
        let cfg = cfg_of("if (c) { return 1; } else { return 2; }");
        let reachable = cfg.reachable_blocks();
        let orphans: Vec<_> = cfg
            .blocks
            .keys()
            .filter(|b| !reachable.contains(b))
            .collect();
        assert!(
            !orphans.is_empty(),
            "expected an orphaned join block, blocks={:?}",
            cfg.blocks.keys().collect::<Vec<_>>()
        );
        for id in orphans {
            assert!(
                cfg.predecessors(*id).is_empty(),
                "blk {id} should be orphaned"
            );
        }
        assert!(reachable.contains(&cfg.entry));
    }

    /// `break l` out of a labelled block goes to the code after it; a bare
    /// `break` in it still leaves the loop around it.
    #[test]
    fn a_labelled_block_is_left_by_its_break() {
        let cfg = cfg_of("l: { if (x) { break l; } g(); } h();");
        let after = block_calling(&cfg, "h");
        assert_eq!(preds(&cfg, after), 2, "{:?}", cfg.edges);
        assert!(reaches(&cfg, cfg.entry, after));
        let cfg = cfg_of("while (c) { l: { if (x) { break; } g(); } } h();");
        let exit = block_calling(&cfg, "h");
        assert_eq!(preds(&cfg, exit), 2, "{:?}", cfg.edges);
    }

    /// The cases of a `switch` are one scope: a function any of them declares
    /// is bound before the dispatch, on every case's path (#529).
    #[test]
    fn a_switch_binds_its_functions_before_it_dispatches() {
        let cfg = cfg_of("switch (k) { case 1: g(); break; case 2: function g() {} }");
        assert!(
            entry_lets(&cfg).iter().any(|v| v == "g"),
            "{:?}",
            cfg.blocks
        );
    }

    /// `var g;` declares a name that already holds the function (#529).
    #[test]
    fn a_var_without_a_value_leaves_a_function_of_its_name() {
        for body in ["function g() {} var g; g();", "var g; g(); function g() {}"] {
            let cfg = cfg_of(body);
            let bound = entry_lets(&cfg);
            assert_eq!(
                bound.iter().filter(|v| *v == "g").count(),
                1,
                "{body}: {bound:?}"
            );
        }
    }

    /// A stray `break` is not valid JavaScript; keep sealing it rather than
    /// invent an edge.
    #[test]
    fn break_with_no_enclosing_loop_stays_unreachable() {
        let cfg = cfg_of("break;");
        assert!(matches!(
            cfg.blocks.get(&cfg.entry).map(|b| &b.term),
            Some(Terminator::Unreachable)
        ));
    }

    /// A throw may come after any statement of a `try` body: the handler is
    /// entered from before the body and after each of its statements (#522).
    #[test]
    fn the_handler_is_entered_after_each_statement_of_the_body() {
        let cfg = cfg_of("let y = 1; try { y = 2; y = 3; } catch { h(y); }");
        let handler = block_calling(&cfg, "h");
        let assigns = |b: BlockId, n: i32| {
            cfg.blocks[&b].stmts.iter().any(|s| {
                matches!(s, Stmt::Assign { var, rhs: Expr::Lit(Prim::Int(k)), .. }
                    if var == "y" && *k == n)
            })
        };
        let into = |from: &dyn Fn(BlockId) -> bool| {
            cfg.edges.iter().any(|e| e.to == handler && from(e.from))
        };
        assert!(into(&|b| assigns(b, 2)), "{:?}", cfg.edges);
        assert!(into(&|b| assigns(b, 3)), "{:?}", cfg.edges);
        assert!(into(&|b| b == cfg.entry), "{:?}", cfg.edges);
    }

    /// A throw out of a handler goes to the enclosing one, or to the
    /// finalizer when there is one.
    #[test]
    fn a_throw_out_of_a_handler_goes_where_a_throw_after_the_try_goes() {
        let edge = |cfg: &CFG, from: &str, to: &str| {
            let (from, to) = (block_calling(cfg, from), block_calling(cfg, to));
            cfg.edges.iter().any(|e| e.from == from && e.to == to)
        };
        let cfg = cfg_of("try { try { a(); } catch { b(); } } catch { h(); }");
        assert!(edge(&cfg, "b", "h"), "{:?}", cfg.edges);
        // The end of the body, the end of the handler, and the throw after `b()`.
        let cfg = cfg_of("try { a(); } catch { b(); } finally { h(); }");
        assert!(edge(&cfg, "b", "h"), "{:?}", cfg.edges);
        assert_eq!(preds(&cfg, block_calling(&cfg, "h")), 3, "{:?}", cfg.edges);
    }
}
