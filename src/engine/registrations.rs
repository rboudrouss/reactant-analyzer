//! The callback-registration relation (ADR-034): which calls in an effect body
//! hand a callback to something that outlives the effect, how often it
//! re-fires, when it can run, and whether the effect's cleanup takes it back.
//!
//! One table, three readers. `stale-closure` asks what a registered callback
//! captures, `missing-cleanup` asks whether a repeating registration is ever
//! torn down, and the slot-writer walk asks which phase a callback handed to
//! one of these calls runs in. Before this module the first two shared a scan
//! in `rules::helpers` and the third kept its own name lists — two whitelists
//! overlapping on timers and promise continuations, free to drift.
//!
//! Computed once at convergence and stored on
//! [`AnalysisResult`](crate::engine::AnalysisResult), the ADR-027 §1 template.
//!
//! **Effect bodies only.** That is the scope both native consumers ask for and
//! the one the Tier-A anchor exposes; a registration in a `useCallback` body is
//! a real thing with no reader, so it stays out until one exists.

use std::collections::HashMap;
use std::sync::Arc;

use crate::engine::listeners::{Dispatches, Events};

use crate::ir::{
    SourceRange,
    cfg::{CFG, Terminator},
    expr::Expr,
    hooks::HookEntry,
    stmt::Stmt,
    types::{BlockId, HookLabel, Var},
};

/// How a registered callback re-fires after the registering call returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Firing {
    /// Fires an unbounded number of times (timer tick, event, subscription).
    Repeating,
    /// Fires once, shortly after registration (timeout, promise, rAF).
    Once,
}

/// When a registered callback can run, relative to the React phases.
///
/// This is the phase *summary* ADR-027 §2 promised and never shipped: a
/// registration argument used to fall to ⊤ in the slot-writer walk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Timing {
    /// A timer: the callback runs on a later turn of the event loop,
    /// provably outside every React phase.
    Deferred,
    /// A microtask, a promise continuation: outside the registering code,
    /// after it, but in its turn — before the event loop yields (#506).
    Microtask,
    /// An external event. The DOM has no synchronous dispatch from
    /// `addEventListener`, so the callback provably does not run during the
    /// registering call — and, while no dispatch of the program may fire
    /// its event, during no React phase ([`Timing::in_program`]).
    Handler,
    /// The registrar may invoke the callback synchronously — an RxJS
    /// `BehaviorSubject` emits to a new subscriber on the spot — so nothing
    /// about the timing is proven and the walk keeps ⊤.
    Unknown,
}

/// A callee that registers a callback surviving the call.
///
/// `method_only` — must be called as `recv.name(…)`; a bare `then(…)` or
/// `subscribe(…)` global is too ambiguous to claim.
#[derive(Debug)]
pub struct Registrar {
    pub name: &'static str,
    /// Index of the callback argument (`addEventListener('click', cb)` → 1).
    pub cb_arg: usize,
    pub firing: Firing,
    pub method_only: bool,
    pub timing: Timing,
    /// Calls that undo this registration. Empty when the registration cannot
    /// be taken back (`queueMicrotask`, a promise continuation).
    pub teardown: &'static [&'static str],
    /// What those calls are handed (#124). `clearInterval` takes the *handle*
    /// the registration returned, `removeEventListener` takes the listener —
    /// comparing the wrong one answers `none-seen` on correct code.
    pub teardown_takes: TeardownArg,
}

/// Which value a teardown call identifies its registration by (#124).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeardownArg {
    /// The callback itself: `removeEventListener(type, h)`, `off(evt, h)`.
    Listener,
    /// The value the registration returned: `clearInterval(id)`.
    Handle,
}

/// The one registrar table. The former `REGISTRARS` in `rules::helpers` and the
/// slot-writer walk's `DEFERRING_GLOBALS` / `DEFERRING_METHODS` were two lists
/// of overlapping names with two different jobs; they are one list with two
/// columns now.
pub const REGISTRARS: &[Registrar] = &[
    Registrar {
        name: "setInterval",
        cb_arg: 0,
        firing: Firing::Repeating,
        method_only: false,
        timing: Timing::Deferred,
        teardown: &["clearInterval"],
        teardown_takes: TeardownArg::Handle,
    },
    Registrar {
        name: "addEventListener",
        cb_arg: 1,
        firing: Firing::Repeating,
        method_only: false,
        timing: Timing::Handler,
        teardown: &["removeEventListener"],
        teardown_takes: TeardownArg::Listener,
    },
    Registrar {
        name: "subscribe",
        cb_arg: 0,
        firing: Firing::Repeating,
        method_only: true,
        timing: Timing::Unknown,
        teardown: &["unsubscribe"],
        teardown_takes: TeardownArg::Listener,
    },
    Registrar {
        name: "on",
        cb_arg: 1,
        firing: Firing::Repeating,
        method_only: true,
        timing: Timing::Unknown,
        teardown: &["off", "removeListener"],
        teardown_takes: TeardownArg::Listener,
    },
    Registrar {
        name: "addListener",
        cb_arg: 1,
        firing: Firing::Repeating,
        method_only: true,
        timing: Timing::Unknown,
        teardown: &["removeListener"],
        teardown_takes: TeardownArg::Listener,
    },
    Registrar {
        name: "setTimeout",
        cb_arg: 0,
        firing: Firing::Once,
        method_only: false,
        timing: Timing::Deferred,
        teardown: &["clearTimeout"],
        teardown_takes: TeardownArg::Handle,
    },
    Registrar {
        name: "setImmediate",
        cb_arg: 0,
        firing: Firing::Once,
        method_only: false,
        timing: Timing::Deferred,
        teardown: &["clearImmediate"],
        teardown_takes: TeardownArg::Handle,
    },
    Registrar {
        name: "requestAnimationFrame",
        cb_arg: 0,
        firing: Firing::Once,
        method_only: false,
        timing: Timing::Deferred,
        teardown: &["cancelAnimationFrame"],
        teardown_takes: TeardownArg::Handle,
    },
    Registrar {
        name: "requestIdleCallback",
        cb_arg: 0,
        firing: Firing::Once,
        method_only: false,
        timing: Timing::Deferred,
        teardown: &["cancelIdleCallback"],
        teardown_takes: TeardownArg::Handle,
    },
    Registrar {
        name: "queueMicrotask",
        cb_arg: 0,
        firing: Firing::Once,
        method_only: false,
        timing: Timing::Microtask,
        teardown: &[],
        teardown_takes: TeardownArg::Handle,
    },
    Registrar {
        name: "then",
        cb_arg: 0,
        firing: Firing::Once,
        method_only: true,
        timing: Timing::Microtask,
        teardown: &[],
        teardown_takes: TeardownArg::Handle,
    },
    Registrar {
        name: "catch",
        cb_arg: 0,
        firing: Firing::Once,
        method_only: true,
        timing: Timing::Microtask,
        teardown: &[],
        teardown_takes: TeardownArg::Handle,
    },
    Registrar {
        name: "finally",
        cb_arg: 0,
        firing: Firing::Once,
        method_only: true,
        timing: Timing::Microtask,
        teardown: &[],
        teardown_takes: TeardownArg::Handle,
    },
];

/// Whether the effect's cleanup takes a registration back.
///
/// Three-valued for the same reason the cleanup verdict is: the unresolvable
/// case folds to the **may-unpaired** side, so it fires downstream and never
/// certifies a teardown that is not there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pairing {
    /// A cleanup this walk could read calls one of the registrar's teardown
    /// names holding the same listener binding. The only value that is a claim.
    Paired,
    /// A readable cleanup with no such call, or no cleanup at all.
    Unpaired,
    /// A cleanup the walk cannot read, or a listener that is not a resolvable
    /// binding — the teardown may be there and may not.
    Unknown,
}

impl Pairing {
    /// `true` unless the teardown is proven. What a rule that fires on a
    /// missing teardown must ask: `Unknown` is a may-fact on the firing side.
    pub fn may_be_unpaired(self) -> bool {
        self != Pairing::Paired
    }
}

/// One callback registration in an effect body.
#[derive(Debug, Clone)]
pub struct Registration {
    /// The effect whose body carries the registration.
    pub effect: HookLabel,
    /// Display name (`setInterval`, `socket.addEventListener`, `.then`). A
    /// message prints [`Registration::shown`].
    pub display: String,
    /// The receiver of a method registrar, when it is a name lowering
    /// minted (`(a ?? window).addEventListener`), which `display` leaves out.
    pub receiver: Option<Var>,
    /// The table row's name — the stable key `display` is not.
    pub registrar: &'static str,
    pub firing: Firing,
    pub timing: Timing,
    /// The callback argument as written. Cloning an `FnLit` bumps an `Arc`:
    /// the body is not copied.
    pub callback: Expr,
    /// The binding the registration's **return value** was assigned to, when
    /// the call sits in a `let`. `clearInterval(id)` names this, not the
    /// callback, and so does the returned-disposer idiom `const u = …; u()`
    /// (#124).
    pub handle: Option<Var>,
    /// The registration takes itself back: `addEventListener(t, h, { once:
    /// true })` removes its own listener after one dispatch, so no teardown is
    /// needed or possible.
    pub self_removing: bool,
    /// Top-level block of the effect body carrying the registration; `None`
    /// when nested in another callback (then never must-reached).
    pub block_id: Option<BlockId>,
    pub span: Option<SourceRange>,
    pub pairing: Pairing,
    /// The event name, when the registrar takes one as a string literal
    /// before the callback (`addEventListener("mousemove", h)`).
    pub event: Option<String>,
}

/// Does this callee **un**register — `removeEventListener`, `unsubscribe`,
/// `clearInterval` and the rest of the table's `teardown` column?
///
/// A teardown takes the callback back; it never calls it. The walk therefore
/// does not descend a function argument in this position, which is what keeps a
/// registered listener's writes from also producing a ⊤ row from the cleanup
/// that removes them (ADR-034 §5). Like every other reading off this table it
/// trusts the name — but unlike the registrar side, trusting it here *narrows*,
/// so the set is deliberately only the teardown partners of registrars already
/// in the table.
pub fn is_teardown(fn_: &Expr) -> bool {
    let name = match fn_.peel_ts() {
        Expr::Var(n) => n.as_str(),
        Expr::FieldAccess { field, .. } => field.as_str(),
        _ => return false,
    };
    REGISTRARS.iter().any(|r| r.teardown.contains(&name))
}

/// Match a callee expression against the registrar table, returning the row and
/// a display name for it.
pub fn match_registrar(fn_: &Expr) -> Option<(&'static Registrar, String)> {
    let (method, root, is_method) = match fn_.peel_ts() {
        Expr::Var(name) => (name.as_str(), None, false),
        Expr::FieldAccess { obj, field } => {
            let root = match obj.peel_ts() {
                Expr::Var(v) => Some(v.as_str()),
                _ => None,
            };
            (field.as_str(), root, true)
        }
        _ => return None,
    };
    let reg = REGISTRARS
        .iter()
        .find(|r| r.name == method && (!r.method_only || is_method))?;
    // A receiver lowering named (`(a ?? window).addEventListener`) is
    // printed by the rule, through [`Registration::shown`].
    let display = match (root.filter(|r| !crate::ir::is_lowering_temp(r)), is_method) {
        (Some(r), _) => format!("{}.{method}", crate::ir::source_name(r)),
        (None, true) => format!(".{method}"),
        (None, false) => method.to_string(),
    };
    Some((reg, display))
}

impl Registration {
    /// How a message names the registrar: [`Registration::display`], with a
    /// receiver lowering named read as the source expression it stands for.
    pub fn shown(&self, names: &crate::ir::SourceNames) -> String {
        match &self.receiver {
            Some(r) => names.describe(&Expr::FieldAccess {
                obj: Box::new(Expr::Var(r.clone())),
                field: self.registrar.to_string(),
            }),
            None => self.display.clone(),
        }
    }
}

// ── Synchronous dispatch (#219) ───────────────────────────────────────────────

impl Timing {
    /// A registrar's timing, given whether some dispatch of the program may
    /// fire an event the callback hears (`reached`).
    ///
    /// `Handler` rests on "the DOM has no synchronous dispatch from
    /// `addEventListener`", and `dispatchEvent` is one: it runs the target's
    /// listeners before it returns, in the dispatching body's phase. Targets
    /// are not resolved, so a listener some dispatch of the program may fire
    /// its event at is ⊤ (fail-closed, as #161's `navigates` does for
    /// navigation-held values); one no dispatch can reach stays a handler
    /// (#422).
    pub fn in_program(self, reached: bool) -> Timing {
        match self {
            Timing::Handler if reached => Timing::Unknown,
            t => t,
        }
    }
}

/// The module objects a body may name (#422, [`ModuleConstInit::Made`]):
/// a call of one of their methods, `X.m(…)`, runs the method — the body of a
/// function literal of a program function, whose dispatches are read where
/// that function is — and is no dispatch itself, whatever its name. A name
/// the body binds anywhere is not the module's (fail closed).
///
/// [`ModuleConstInit::Made`]: crate::ir::ModuleConstInit::Made
pub(crate) struct Methods<'a> {
    consts: Option<&'a HashMap<Var, crate::ir::ModuleConstInit>>,
    bound: std::collections::HashSet<Var>,
    /// What the bodies bind each name to, for a callee read off the object
    /// a package's hook returned ([`crate::engine::store::registry_member`]).
    bindings: HashMap<Var, Vec<Expr>>,
    /// The program's module scope, which says what global is the
    /// language's ([`crate::engine::listeners::language_receiver`]).
    /// `None`: no global is known to be.
    scope: Option<&'a crate::engine::ModuleScope>,
}

impl<'a> Methods<'a> {
    /// No module object.
    pub(crate) fn none() -> Self {
        Methods {
            consts: None,
            bound: Default::default(),
            bindings: HashMap::new(),
            scope: None,
        }
    }

    /// Does the call of `fn_` resolve before a name of the DOM table may
    /// read it, in the order the call relation reads one
    /// ([`crate::engine::calls::Targets::settled_before_dom_table`]): a
    /// module object's method, a member a package's registry entry names, a
    /// method of a receiver surely no DOM object?
    pub(crate) fn settles(&self, fn_: &Expr) -> bool {
        self.runs_method(fn_)
            || crate::engine::store::registry_member(fn_, &|v| {
                self.bindings
                    .get(v)
                    .map(|rs| rs.iter().collect())
                    .unwrap_or_default()
            })
            || self.language_method(fn_)
    }

    /// The module `const`s `consts` of the bodies `cfgs`, which bind the
    /// names `params` and every name they bind themselves, in the program
    /// whose module scope is `scope`.
    pub(crate) fn of<'c>(
        consts: Option<&'a HashMap<Var, crate::ir::ModuleConstInit>>,
        scope: &'a crate::engine::ModuleScope,
        cfgs: impl IntoIterator<Item = &'c CFG>,
        params: impl IntoIterator<Item = &'c Var>,
    ) -> Self {
        let mut bound: std::collections::HashSet<Var> = params.into_iter().cloned().collect();
        let mut bindings: HashMap<Var, Vec<Expr>> = HashMap::new();
        for cfg in cfgs {
            crate::engine::fixpoint::bound_names(cfg, &mut bound);
            for block in cfg.blocks.values() {
                for stmt in &block.stmts {
                    if let Stmt::Let { var, rhs, .. } | Stmt::Assign { var, rhs, .. } = stmt {
                        bindings.entry(var.clone()).or_default().push(rhs.clone());
                    }
                }
            }
        }
        Methods {
            consts,
            bound,
            bindings,
            scope: Some(scope),
        }
    }

    /// Is `fn_` a method of a receiver surely no DOM object, as spelled
    /// ([`crate::engine::listeners::language_receiver`])?
    fn language_method(&self, fn_: &Expr) -> bool {
        let Some(scope) = self.scope else {
            return false;
        };
        fn_.method_receiver().is_some_and(|obj| {
            crate::engine::listeners::language_receiver(obj, &|g| {
                !self.bound.contains(g) && scope.builtin_global(g)
            })
        })
    }

    /// Is `fn_` a method of a module object, read off its `const`?
    fn runs_method(&self, fn_: &Expr) -> bool {
        let Expr::FieldAccess { obj, field } = fn_.peel_ts() else {
            return false;
        };
        let Expr::Var(name) = obj.peel_ts() else {
            return false;
        };
        !self.bound.contains(name)
            && matches!(
                self.consts.and_then(|c| c.get(name)),
                Some(crate::ir::ModuleConstInit::Made(o)) if o.method(field)
            )
    }
}

/// The events `cfg`'s dispatching calls fire, nested functions included,
/// joined into `out`: a call of `dispatchEvent`, of `emit` on a receiver,
/// or of an element method that fires events before it returns
/// ([`fired_events`](crate::engine::listeners::fired_events)), but a call of
/// a module object's method ([`Methods`]); and a write that navigates
/// ([`fired_by_write`](crate::engine::listeners::fired_by_write), #428).
pub(crate) fn dispatches_events(cfg: &CFG, methods: &Methods<'_>, out: &mut Dispatches) {
    cfg.for_each_expr(&mut |e| expr_dispatches_events(e, methods, out));
    for block in cfg.blocks.values() {
        for stmt in &block.stmts {
            let written = match stmt {
                Stmt::MemberWrite {
                    key: crate::ir::stmt::MemberKey::Field(field),
                    ..
                } => Some(field.as_str()),
                Stmt::Assign { var, .. } if var == "location" => Some(var.as_str()),
                _ => None,
            };
            if let Some(fired) = written.and_then(crate::engine::listeners::fired_by_write) {
                out.add(&fired);
            }
        }
    }
}

fn expr_dispatches_events(e: &Expr, methods: &Methods<'_>, out: &mut Dispatches) {
    if let Expr::Call { fn_, args, .. } | Expr::New { fn_, args, .. } = e
        && let Some(fired) = crate::engine::listeners::fired_events(
            fn_,
            args,
            &crate::engine::listeners::no_consts,
            crate::engine::listeners::Root::Unknown,
            None,
        )
        && !(matches!(e, Expr::Call { .. }) && methods.settles(fn_))
    {
        out.add(&fired);
    }
    match e {
        Expr::FnLit { body_cfg, .. } => dispatches_events(body_cfg, methods, out),
        other => other.for_each_child(&mut |c| expr_dispatches_events(c, methods, out)),
    }
}

/// [`dispatches_events`] over one component or hook body and every hook it
/// calls, the expressions its entries keep included.
pub(crate) fn body_dispatches_events(
    cfg: &CFG,
    hooks: &[HookEntry],
    methods: &Methods<'_>,
    out: &mut Dispatches,
) {
    dispatches_events(cfg, methods, out);
    for hook in hooks {
        if let Some(body) = hook.body_cfg() {
            dispatches_events(body, methods, out);
        }
        match hook {
            HookEntry::State { init, .. } | HookEntry::Ref { init, .. } => {
                expr_dispatches_events(init, methods, out)
            }
            HookEntry::Custom { args, .. } => {
                for arg in args {
                    expr_dispatches_events(arg, methods, out);
                }
            }
            _ => {}
        }
    }
}

/// The module objects one component or hook body may name: its file's
/// module `const`s `consts`, but what the body, its hooks' bodies and
/// `params` bind.
pub(crate) fn body_methods<'a>(
    consts: Option<&'a HashMap<Var, crate::ir::ModuleConstInit>>,
    scope: &'a crate::engine::ModuleScope,
    cfg: &CFG,
    hooks: &[HookEntry],
    params: &[Var],
) -> Methods<'a> {
    let hook_params: Vec<Var> = hooks
        .iter()
        .flat_map(|h| h.body_params().iter().cloned())
        .collect();
    Methods::of(
        consts,
        scope,
        std::iter::once(cfg).chain(hooks.iter().filter_map(|h| h.body_cfg())),
        params.iter().chain(&hook_params),
    )
}

/// The events every body of the program — component, custom hook or
/// utility — may fire itself; `modules` names each file's module `const`s.
pub(crate) fn program_dispatches_events(
    components: &crate::engine::ComponentRegistry,
    hooks: &crate::engine::HookRegistry,
    utilities: &crate::engine::FunctionRegistry,
    modules: &crate::engine::ModuleScope,
) -> Dispatches {
    let mut out = Dispatches::default();
    for c in components.all_components() {
        let methods = body_methods(
            Some(&*c.module_consts),
            modules,
            &c.render_cfg,
            &c.hooks,
            std::slice::from_ref(&c.param),
        );
        body_dispatches_events(&c.render_cfg, &c.hooks, &methods, &mut out);
    }
    for h in hooks.all_keys().iter().filter_map(|k| hooks.get(k)) {
        let methods = body_methods(
            modules.consts(&h.file),
            modules,
            &h.body_cfg,
            &h.hooks,
            &h.params,
        );
        body_dispatches_events(&h.body_cfg, &h.hooks, &methods, &mut out);
    }
    for f in utilities.all_functions() {
        let methods = Methods::of(modules.consts(&f.file), modules, [&f.body_cfg], &f.params);
        dispatches_events(&f.body_cfg, &methods, &mut out);
    }
    out
}

// ── The relation ──────────────────────────────────────────────────────────────

/// Collect every registration in the component's effect bodies, each row
/// carrying its pairing verdict against that effect's own cleanup.
///
/// Depth 2 is what both former native scans used: a registration one helper
/// call or one callback deep still counts, nothing deeper does.
///
/// `dispatches`: the events the program's dispatches may fire
/// ([`Timing::in_program`]): an `addEventListener` row is ⊤ when one of them
/// is its event.
pub(crate) fn collect_registrations(
    render_cfg: &CFG,
    hooks: &[HookEntry],
    dispatches: &Dispatches,
) -> Vec<Registration> {
    let render_fns = crate::engine::setters::collect_fn_bindings(render_cfg);
    let mut out = Vec::new();

    for hook in hooks {
        let HookEntry::Effect {
            label, body_cfg, ..
        } = hook
        else {
            continue;
        };
        let mut fns = crate::engine::setters::collect_fn_bindings(body_cfg);
        for (k, v) in &render_fns {
            fns.entry(k.clone()).or_insert_with(|| Arc::clone(v));
        }
        let mut rows = Vec::new();
        scan_cfg(body_cfg, &fns, 2, None, *label, &mut rows);
        let cleanups = cleanup_bodies(body_cfg);
        for row in &mut rows {
            row.pairing = pair(row, &cleanups, &fns);
            let hears = Events::of_name(row.event.as_deref());
            row.timing = row.timing.in_program(dispatches.reach(&hears));
        }
        out.append(&mut rows);
    }
    out
}

/// What an effect body hands back as a teardown.
enum Cleanups<'c> {
    /// No exit returns anything: there is provably nothing to pair with.
    None,
    /// Bodies the walk could read. Non-empty.
    Bodies(Vec<&'c CFG>),
    /// Some exit returns something unreadable — a call result, an
    /// unresolvable name. The teardown may be in there.
    Opaque,
}

/// The teardown bodies of an effect, at [`crate::ir::bindings::fn_binding_in`]'s
/// certainty bar: `return () => …`, and `return unsubscribe` where the name is
/// bound to exactly one literal in this body. Anything else is `Opaque`.
fn cleanup_bodies(body: &CFG) -> Cleanups<'_> {
    use crate::ir::expr::Prim;
    let mut bodies = Vec::new();
    let mut opaque = false;
    for block in body.blocks.values() {
        let Terminator::Return(expr, _) = &block.term else {
            continue;
        };
        match expr.peel_ts() {
            Expr::FnLit { body_cfg, .. } => bodies.push(&**body_cfg),
            Expr::Lit(Prim::Unit) => {}
            Expr::Var(v) => match crate::ir::bindings::fn_binding_in(v, body) {
                Some((_, cfg)) => bodies.push(cfg),
                None => opaque = true,
            },
            _ => opaque = true,
        }
    }
    match (bodies.is_empty(), opaque) {
        (_, true) => Cleanups::Opaque,
        (true, false) => Cleanups::None,
        (false, false) => Cleanups::Bodies(bodies),
    }
}

/// Does one of the cleanups undo this registration?
///
/// The listener must be the same **binding**: `removeEventListener('x', h)`
/// against `addEventListener('x', h)`. Matching on the teardown name alone
/// would certify exactly the shape `subscribe-with-fresh-listener` exists to
/// catch — a cleanup that removes a *different* listener.
fn pair(row: &Registration, cleanups: &Cleanups, fns: &HashMap<Var, Arc<CFG>>) -> Pairing {
    let Some(reg) = REGISTRARS.iter().find(|r| r.name == row.registrar) else {
        return Pairing::Unknown;
    };
    if reg.teardown.is_empty() {
        // Nothing can undo a promise continuation. That is a claim, not an
        // absence of evidence.
        return Pairing::Unpaired;
    }
    // A registration that takes itself back needs no cleanup at all, and no
    // cleanup could name it (#124).
    if row.self_removing {
        return Pairing::Paired;
    }
    // An effect that returns nothing on any path takes nothing back, whatever
    // shape the listener has. This is decided before anything else is looked at
    // — it is the one case where the absence is total.
    let bodies = match cleanups {
        Cleanups::None => return Pairing::Unpaired,
        Cleanups::Opaque => return Pairing::Unknown,
        Cleanups::Bodies(b) => b,
    };

    // Three teardown shapes, and reading the wrong one answers `none-seen` on
    // correct code (#124):
    //
    //   handle-valued   `const id = setInterval(f, ms)` / `clearInterval(id)`
    //   disposer-valued `const u = s.subscribe(f)`      / `u()`
    //   listener-valued `el.addEventListener(t, h)`     / `removeEventListener(t, h)`
    //
    // The first two are the same fact — what the registration *returned* — and
    // apply whatever the registrar's own column says, because the disposer
    // idiom is available to every registrar that returns something.
    if let Some(handle) = &row.handle
        && bodies
            .iter()
            .any(|c| releases_handle(c, reg.teardown, handle, fns, 2) || invokes(c, handle, fns, 2))
    {
        return Pairing::Paired;
    }

    // The listener-valued shape needs a listener that is a name to compare.
    if reg.teardown_takes == TeardownArg::Listener
        && let Expr::Var(listener) = row.callback.peel_ts()
        && bodies
            .iter()
            .any(|c| tears_down(c, reg.teardown, listener, fns, 2))
    {
        return Pairing::Paired;
    }

    // Nothing matched. Whether that is a claim depends on whether there was
    // anything to compare: a handle-valued registration whose result is not
    // bound, or a listener-valued one whose callback is an inline literal, was
    // never comparable in the first place.
    let comparable = row.handle.is_some()
        || (reg.teardown_takes == TeardownArg::Listener
            && matches!(row.callback.peel_ts(), Expr::Var(_)));
    if comparable {
        Pairing::Unpaired
    } else {
        Pairing::Unknown
    }
}

/// Is there a `teardown(handle)` call in this cleanup body — the handle-valued
/// shape, `clearInterval(id)`?
fn releases_handle(
    cfg: &CFG,
    names: &[&'static str],
    handle: &Var,
    fns: &HashMap<Var, Arc<CFG>>,
    depth: usize,
) -> bool {
    tears_down(cfg, names, handle, fns, depth)
}

/// Is the handle itself *called* in this cleanup body — the returned-disposer
/// idiom, `const u = s.subscribe(f); return () => u()`?
fn invokes(cfg: &CFG, handle: &Var, fns: &HashMap<Var, Arc<CFG>>, depth: usize) -> bool {
    let mut hit = false;
    cfg.for_each_expr(&mut |e| hit = hit || invokes_in_expr(e, handle, fns, depth));
    hit
}

/// Method names that dispose of a handle. `u.unsubscribe()` counts;
/// `s.emit('bye')` does not — and `Paired` is the one verdict that suppresses,
/// so the set is closed rather than "any method called on the handle".
const DISPOSERS: &[&str] = &[
    "unsubscribe",
    "dispose",
    "cancel",
    "close",
    "destroy",
    "remove",
    "off",
    "abort",
];

fn invokes_in_expr(expr: &Expr, handle: &Var, fns: &HashMap<Var, Arc<CFG>>, depth: usize) -> bool {
    if let Expr::Call { fn_, .. } = expr {
        match fn_.peel_ts() {
            // `u()`, and `u.unsubscribe()` — a disposer object counts too, but
            // only for a name that disposes.
            Expr::Var(n) if n == handle => return true,
            Expr::FieldAccess { obj, field }
                if matches!(obj.peel_ts(), Expr::Var(n) if n == handle)
                    && DISPOSERS.contains(&field.as_str()) =>
            {
                return true;
            }
            Expr::Var(n) => {
                if depth > 0
                    && let Some(body) = fns.get(n)
                    && invokes(body, handle, fns, depth - 1)
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    let mut hit = false;
    expr.for_each_child(&mut |c| hit = hit || invokes_in_expr(c, handle, fns, depth));
    hit
}

/// Is there a `teardown(…, listener, …)` call in this cleanup body?
fn tears_down(
    cfg: &CFG,
    names: &[&'static str],
    listener: &Var,
    fns: &HashMap<Var, Arc<CFG>>,
    depth: usize,
) -> bool {
    let mut hit = false;
    cfg.for_each_expr(&mut |e| hit = hit || teardown_in_expr(e, names, listener, fns, depth));
    hit
}

fn teardown_in_expr(
    expr: &Expr,
    names: &[&'static str],
    listener: &Var,
    fns: &HashMap<Var, Arc<CFG>>,
    depth: usize,
) -> bool {
    if let Expr::Call { fn_, args, .. } = expr {
        let called = match fn_.peel_ts() {
            Expr::Var(n) => Some(n.as_str()),
            Expr::FieldAccess { field, .. } => Some(field.as_str()),
            _ => None,
        };
        if let Some(called) = called {
            if names.contains(&called)
                && args
                    .iter()
                    .any(|a| matches!(a.peel_ts(), Expr::Var(v) if v == listener))
            {
                return true;
            }
            // A teardown one local helper deep still tears down.
            if depth > 0
                && let Some(body) = fns.get(called)
                && tears_down(body, names, listener, fns, depth - 1)
            {
                return true;
            }
        }
    }
    let mut hit = false;
    expr.for_each_child(&mut |c| hit = hit || teardown_in_expr(c, names, listener, fns, depth));
    hit
}

/// `addEventListener(type, listener, { once: true })` removes its own listener
/// after one dispatch, so there is nothing for a cleanup to take back (#124).
/// The boolean third argument is `capture`, not `once`, and does not count.
fn is_self_removing(reg: &Registrar, args: &[Expr]) -> bool {
    reg.name == "addEventListener"
        && Expr::positional_args(args)
            .get(2)
            .is_some_and(|o| match o.peel_ts() {
                Expr::ObjectLit { fields, .. } => matches!(
                    crate::ir::expr::object_member(fields, "once").map(Expr::peel_ts),
                    Some(Expr::Lit(crate::ir::expr::Prim::Bool(true)))
                ),
                _ => false,
            })
}

// ── The scan ──────────────────────────────────────────────────────────────────

/// Scan a CFG for callback registrations. `fixed_block`:
/// - `None` → this IS the effect body; each statement carries its own block ID
///   (usable for must-reach);
/// - `Some(b)` → nested context (a helper called inline keeps the caller's
///   block, a callback body gets `Some(None)`).
fn scan_cfg(
    cfg: &CFG,
    fns: &HashMap<Var, Arc<CFG>>,
    depth: usize,
    fixed_block: Option<Option<BlockId>>,
    effect: HookLabel,
    out: &mut Vec<Registration>,
) {
    for (&bid, block) in &cfg.blocks {
        let block_id = fixed_block.unwrap_or(Some(bid));
        for stmt in &block.stmts {
            // `const id = setInterval(…)` binds the handle the teardown will
            // name (#124). Only the outermost expression of the `let` is the
            // registration whose result this binds — a nested one further in
            // is somebody else's value.
            let (expr, span, handle) = match stmt {
                Stmt::ExprStmt(e, span) => (e, *span, None),
                Stmt::Let { var, rhs, span } | Stmt::Assign { var, rhs, span } => {
                    (rhs, *span, Some(var.clone()))
                }
                Stmt::MemberWrite { rhs, span, .. } => (rhs, *span, None),
            };
            scan_expr(expr, span, block_id, fns, depth, effect, handle, out);
        }
        match &block.term {
            Terminator::Return(e, _) | Terminator::Branch { cond: e, .. } => {
                scan_expr(e, None, block_id, fns, depth, effect, None, out);
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn scan_expr(
    expr: &Expr,
    span: Option<SourceRange>,
    block_id: Option<BlockId>,
    fns: &HashMap<Var, Arc<CFG>>,
    depth: usize,
    effect: HookLabel,
    handle: Option<Var>,
    out: &mut Vec<Registration>,
) {
    match expr {
        Expr::Call { fn_, args, .. } => {
            if let Some((reg, display)) = match_registrar(fn_)
                && let Some(cb) = Expr::positional_args(args).get(reg.cb_arg)
            {
                out.push(Registration {
                    effect,
                    display,
                    receiver: match fn_.peel_ts() {
                        Expr::FieldAccess { obj, .. } => match obj.peel_ts() {
                            Expr::Var(v) if crate::ir::is_lowering_temp(v) => Some(v.clone()),
                            _ => None,
                        },
                        _ => None,
                    },
                    registrar: reg.name,
                    firing: reg.firing,
                    timing: reg.timing,
                    callback: cb.clone(),
                    handle: handle.clone(),
                    self_removing: is_self_removing(reg, args),
                    block_id,
                    span,
                    pairing: Pairing::Unknown,
                    event: args[..reg.cb_arg].first().and_then(|a| match a.peel_ts() {
                        Expr::Lit(crate::ir::expr::Prim::String(s)) => Some(s.clone()),
                        _ => None,
                    }),
                });
            }
            // Direct call of a locally-bound helper executes inline: the
            // registration inside it happens on the caller's block (B6).
            if depth > 0
                && let Expr::Var(name) = fn_.peel_ts()
                && let Some(body) = fns.get(name)
            {
                scan_cfg(body, fns, depth - 1, Some(block_id), effect, out);
            }
            // Descend: chained receivers (`p.then(a).then(b)`), callback
            // bodies (a registration inside another callback is never
            // must-reached), plain args.
            scan_expr(fn_, span, block_id, fns, depth, effect, None, out);
            for arg in args {
                match arg {
                    Expr::FnLit { body_cfg, .. } if depth > 0 => {
                        scan_cfg(body_cfg, fns, depth - 1, Some(None), effect, out);
                    }
                    _ => scan_expr(arg, span, block_id, fns, depth, effect, None, out),
                }
            }
        }
        other => {
            other.for_each_child(&mut |c| {
                scan_expr(c, span, block_id, fns, depth, effect, None, out)
            });
        }
    }
}
