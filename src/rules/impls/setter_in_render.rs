use crate::rules::RuleCtx;
use std::collections::{HashMap, HashSet};

use crate::domains::StateValue;
use crate::ir::{
    ComponentId,
    cfg::CFG,
    expr::Expr,
    stmt::Stmt,
    types::{BlockId, HookLabel, Var},
};

use crate::engine::guards::{Invariance, LoopFacts, converges_once_written};
use crate::engine::triggers::{Always, Rerun};
use crate::engine::{Change, Handover, SlotWriter, WriterPhase, WriterRegion, triggers_of};
use crate::ir::hooks::HookEntry;
use crate::rules::api::query::must_render_write;
use crate::rules::helpers::eval_in_exit_env;
use crate::rules::{
    Diagnostic, ExitDominance, MustResult, Rule, SetterRef, must_alias_scopes,
    must_dominates_all_exits, must_state_vals,
};

/// Fires when a state setter is called directly in the render body either a
/// local setter (`StateSetter`) or a parent-component setter passed as a prop.
/// A `useMemo` body runs during render too, and its writes are reported with
/// the memo's re-run class (#249).
///
/// Rule names emitted in diagnostics:
/// - `"setter-in-render"`        local `useState` setter called in render.
/// - `"cross-setter-in-render"`  parent's setter (prop) called in render.
///
/// Severity:
/// - `Error`   call block dominates all render exits (unconditional), and,
///   for a parent's setter, the write stores a new reference at every call:
///   React drops a parent's update that stores what its slot holds (#447).
/// - `Warning` conditional path or nested FnLit (dominance unknowable).
/// - `Info`    a setter handed to code the analysis does not see (a package's,
///   which the walk proves) or does not follow (the program's, `row`): a
///   limit of the analysis, behind `--info`. A hand-over to the program's
///   code is a Warning under `warnUnfollowedHandOvers`.
///
/// Silence: the sanctioned "adjust state during render" idiom — a
/// **conditional local** call whose dominating guards read the slot it
/// writes, such that once the written value sits in the slot the guard is
/// dead (`if (changed && open) setOpen(false)`). React explicitly allows
/// this shape (one convergent extra render, no loop); warning on it is
/// noise. Cross-component calls are never silenced: a guard proves nothing
/// about another component's slot.
pub struct SetterInRender;

impl SetterInRender {
    const NAME: &'static str = "setter-in-render";
}

impl Rule for SetterInRender {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    fn reads_models(&self) -> bool {
        true
    }

    fn safe_check(&self, ctx: &RuleCtx) -> Option<crate::rules::SafeCheck> {
        let (result, component) = (ctx.program(), ctx.component());
        use crate::engine::HookKind;
        // Local setters exist iff the component has a useState slot.
        crate::rules::has_hook_kind(result, component, HookKind::State).then_some(
            crate::rules::SafeCheck {
                rule: Self::NAME,
                message: "no setter call during render fails to settle",
            },
        )
    }

    fn check(&self, ctx: &RuleCtx) -> Vec<Diagnostic> {
        let comp_result = &ctx.program().components[&ctx.component()];
        // Dominance over exits, built once (not per call × exit). A call block
        // dominating every exit ⟹ it runs unconditionally ⟹ the certified Error;
        // otherwise conditional ⟹ Warning.
        let exit_dom = ExitDominance::of(&comp_result.render_cfg);
        let mut out = self.render_writes(ctx, &exit_dom);
        out.extend(self.memo_writes(ctx, &exit_dom));
        group_hand_overs(out, &ctx.program().display_name(ctx.component()))
    }
}

/// One row per hand-over (#377): the rows of one rule that hand setters to
/// code with no timing summary at one site of this component become one row
/// listing them all. The key is (rule, site), within the component the rule
/// runs on: the claim is about one statement of that component handing
/// values to one unseen callee, and the setters those values carry are what
/// it hands, not separate findings — every other row, a setter called
/// during render included, keeps one row per setter. A row with no site is
/// never grouped. The level and whose code the setters went to are in the
/// key too: a site that hands one setter to a package's code and another to
/// code the walk cannot prove is one is two rows, each saying what its
/// setters were handed to, and a group never shows a Warning's setter at
/// Info. The setters are listed in their sorted order, each once; `var`,
/// `hook_label` and the witness are the first one's, its peers' distinct
/// witness steps follow.
///
/// A dispatch row (#407) is grouped the same way, by its call too: the rows
/// of one rule whose writes the listeners of one dispatching call make are
/// one row of that call, listing the setters — after each write was judged
/// on its own, so no value of one write stands for another's.
fn group_hand_overs(rows: Vec<Diagnostic>, component: &str) -> Vec<Diagnostic> {
    type Key = (
        std::borrow::Cow<'static, str>,
        crate::ir::SourceRange,
        u8,
        Option<Handover>,
        Option<crate::rules::DispatchRef>,
    );
    let mut out: Vec<Diagnostic> = Vec::with_capacity(rows.len());
    let mut groups: Vec<Vec<Diagnostic>> = Vec::new();
    let mut at: HashMap<Key, usize> = HashMap::new();
    for d in rows {
        let Some(range) = d.range.filter(|_| !d.setters.is_empty()) else {
            out.push(d);
            continue;
        };
        match at.entry((
            d.rule.clone(),
            range,
            d.severity().rank(),
            d.handed_to,
            d.dispatch.clone(),
        )) {
            std::collections::hash_map::Entry::Occupied(g) => groups[*g.get()].push(d),
            std::collections::hash_map::Entry::Vacant(g) => {
                g.insert(groups.len());
                groups.push(vec![d]);
            }
        }
    }
    for mut group in groups {
        group.sort_by(|a, b| {
            (&a.setters, a.hook_label, &a.var).cmp(&(&b.setters, b.hook_label, &b.var))
        });
        let mut rest = group.into_iter();
        let Some(mut row) = rest.next() else { continue };
        for d in rest {
            for s in d.setters {
                if !row.setters.contains(&s) {
                    row.setters.push(s);
                }
            }
            for n in d.notes {
                if !row.notes.contains(&n) {
                    row.notes.push(n);
                }
            }
        }
        let warned = row.severity() == crate::rules::Severity::Warning;
        row.message = match (&row.dispatch, row.handed_to) {
            (Some(at), to) => dispatch_message(at, &row.setters, to, warned),
            (None, Some(to)) => hand_over_message(&row.setters, component, to, warned),
            (None, None) => row.message,
        };
        out.push(row);
    }
    out
}

/// The row of a write a listener makes when a dispatching call of the
/// render runs it (#407): the call's row, at the call, carrying the setter
/// (`group_hand_overs` makes one row of a call's writes). Never an Error:
/// the dispatch may reach none of the listeners. A call that sits in code
/// handed to a callee the analysis does not see or follow states the same
/// ignorance as a setter hand-over, and takes its level (#401, #480, #507):
/// the one [`row`] decides. A call the render makes is a Warning.
fn dispatch_row(
    ctx: &RuleCtx,
    w: &SlotWriter,
    wording: &Wording,
    at: &crate::engine::setters::DispatchSite,
) -> Diagnostic {
    let result = ctx.program();
    let parent = w.owner.map(|p| result.display_name(p));
    let setter = SetterRef {
        name: wording.name.clone(),
        var: parent.as_ref().map(|_| w.setter.clone()),
        parent,
        through: wording.through.clone(),
    };
    let unknown = w.phase == WriterPhase::Unknown;
    let rule = hand_over_rule(&setter);
    let dispatch = crate::rules::DispatchRef {
        call: at.spelled(ctx.source_names()),
        unknown,
    };
    let warned = is_warned(w.handover, ctx);
    let handover = unknown.then_some(w.handover);
    let message = dispatch_message(&dispatch, std::slice::from_ref(&setter), handover, warned);
    let mut d = match handover {
        Some(to) => hand_over_row(rule, setter, to, warned, message),
        None => Diagnostic::warn(rule, message).with_setter(setter),
    };
    d = match w.owner {
        None => d.with_label(w.slot),
        Some(_) => d.with_var(w.setter.clone()),
    };
    if let Some(r) = at.span.or(w.span) {
        d = d.with_range(r);
    }
    // Witness: the listener's write, where it is.
    d = d.with_step(
        wording.step(w),
        None,
        w.span,
        &ctx.names(&crate::rules::api::witness::fallback_name),
    );
    d.dispatch = Some(dispatch);
    d
}

/// The wording of a dispatch row (#407): the call fires events, which run
/// the listeners they may reach, whose writes these setters are — in the
/// render, or, for a call in code handed to a callee with no timing
/// summary, at whatever time that code runs it. `handover` says whose code
/// that is and `warned` whether the row is a Warning, which keeps the
/// sentence of a callee with no timing summary for the program's, as
/// [`hand_over_message`] does. It names no component: the row is the call's,
/// through every component it is reported through
/// ([`crate::driver::locations`]).
pub(crate) fn dispatch_message(
    at: &crate::rules::DispatchRef,
    setters: &[SetterRef],
    handover: Option<Handover>,
    warned: bool,
) -> String {
    let parents = setters.first().is_some_and(|s| s.parent.is_some());
    let shared = {
        let through = setters.first().and_then(|s| s.through.as_ref());
        setters.iter().all(|s| s.through.as_ref() == through)
    };
    let what = match setters {
        [s] => match &s.parent {
            None => setter_phrase(s.name.as_deref()),
            Some(p) => format!("{} of `{p}`", setter_phrase(s.name.as_deref())),
        },
        _ => {
            let named: Vec<String> = setters
                .iter()
                .take(SetterRef::NAMED)
                .map(|s| s.entry(!shared))
                .collect();
            let list = match (setters.len() - named.len(), named.split_last()) {
                (0, Some((last, init))) => format!("{} and {last}", init.join(", ")),
                (more, _) => format!("{} and {more} more", named.join(", ")),
            };
            match parents {
                false => format!("{} setters ({list})", setters.len()),
                true => format!(
                    "{} state setters of parent components ({list})",
                    setters.len()
                ),
            }
        }
    };
    let renders = match (parents, setters) {
        (false, _) => "this re-renders on every render".to_string(),
        (true, [s]) => format!(
            "the render re-renders `{}` on every render",
            s.parent.as_deref().unwrap_or_default()
        ),
        (true, _) => "the render re-renders their components on every render".to_string(),
    };
    match at.unknown {
        false => format!(
            "this `{}` fires events during render, and the listeners they may reach call \
             {what}: {renders}",
            at.call
        ),
        true => format!(
            "this `{}` sits in code handed to {}, and the listeners its events may reach \
             call {what}. If that code runs it during render, {renders}; if it runs it only \
             from event handlers, there is nothing to fix",
            at.call,
            match (handover, warned) {
                (Some(Handover::Package), _) => "package code the analysis does not see",
                (_, true) => "a callee with no timing summary",
                (_, false) => "code of the program the analysis does not follow",
            }
        ),
    }
}

impl SetterInRender {
    /// The writes the render body runs, as the writer relation reads them off
    /// the call relation (ADR-047): one row per (call site, slot), the rows
    /// the Tier-A `render_setter_calls` relation lists too (#281). A write
    /// through a local setter, an alias, a stored pair, a parent's prop or a
    /// closure the render runs is the relation's answer, never a name table.
    fn render_writes(&self, ctx: &RuleCtx, exit_dom: &ExitDominance) -> Vec<Diagnostic> {
        let (result, component) = (ctx.program(), ctx.component());
        let comp_result = &result.components[&component];
        let names = ctx.source_names();
        let rows: Vec<&SlotWriter> = render_rows(comp_result)
            .chain(microtask_rows(comp_result, WriterRegion::Render))
            .collect();
        if rows.is_empty() {
            return vec![];
        }

        // The bodies a binder in refuses a render name's must-alias. The
        // convergence proof rebinds a name to the written value, which claims
        // the name IS the slot: the must-alias, never the may table (#231).
        let scopes = must_alias_scopes(&comp_result.render_cfg, &comp_result.hooks);
        let state_vals = crate::engine::guards::must_slot_paths(
            &comp_result.render_cfg,
            &scopes,
            &must_state_vals(&comp_result.render_cfg, &scopes),
        );
        let members = crate::engine::guards::MemberWrites::of(comp_result);
        // The names some body of the component assigns, made once and only
        // when a closure's settling proof needs them.
        let assigned = std::cell::OnceCell::new();
        // What a settling proof reads as held across the passes of the
        // render loop (#331): only the writes that may run in a render pass
        // run between two of them. Made once, when a proof needs it.
        let facts = std::cell::OnceCell::new();
        let moving = render_pass_slots(result, component);
        let store_moves = comp_result
            .slot_writers
            .iter()
            .any(|w| w.writes_store() && in_render_pass(w));
        let free = |v: &str| v == comp_result.param || comp_result.module_consts.contains_key(v);
        let between = || Between {
            invariance: facts
                .get_or_init(|| LoopFacts::of(comp_result, ctx.cache().written()))
                .invariance(store_moves),
            render: &comp_result.render_cfg,
            moving: &moving,
            free: &free,
        };
        let all = rows.clone();
        let judge = |w: &SlotWriter| -> Option<Diagnostic> {
            let sync = w.phase == WriterPhase::Render;
            if w.microtask && microtask_settles(w, result, component) {
                return None;
            }
            // Unconditional write ⟹ a `Certified` proof — the only path to
            // Error. The row is placed only where it runs synchronously in
            // the render, at least once per pass of its block, through a call
            // the relation is sure writes that one slot (ADR-047, design-walk
            // §3); its block must dominate every exit (#279). A ⊤ row is
            // never certain, whatever block it sits in.
            // A parent's slot takes a normal update, which React drops when
            // it stores what the slot holds (the eager bailout): only a
            // write that stores a new reference at every call re-renders the
            // parent at every render (#447). The rendering component's own
            // slot takes a render-phase update, which nothing drops.
            let changes = w.owner.is_none() || w.written.change == Change::Must;
            let proof = match sync.then_some(w.placed).flatten() {
                Some(block) if changes => match must_render_write(exit_dom, block) {
                    MustResult::All(c) => Some(c),
                    _ => None,
                },
                _ => None,
            };
            // Sanctioned adjust-during-render idiom: a conditional local
            // write whose guards die once the written value is in the slot
            // converges after one extra render. Only for the slot's sole
            // render-pass write: with two, the next render reads whichever
            // ran last. The guards are the write's own: the render's, or
            // those of a closure the render runs synchronously
            // (`[1].forEach(() => { if (n !== 1) setN(1); })`, #269). A
            // render-phase update re-renders whatever it stores, so only a
            // dead guard ends it: what an updater stores is its return
            // (#443).
            if proof.is_none()
                && sync
                && w.owner.is_none()
                && w.written.expr.is_some()
                && let Some((site, bid)) = w.own
                && sole_render_writer(result, component, w.slot)
            {
                let between = between();
                let render = &comp_result.render_cfg;
                let settles = match site {
                    None => converges_once_written(
                        render,
                        bid,
                        &state_vals,
                        &members,
                        w.slot,
                        &w.written.stored_value(|e| eval_in_exit_env(e, comp_result)),
                        w.written.stored_expr(),
                        &|e| between.holds(e, render, &|x| eval_in_exit_env(x, comp_result)),
                        &comp_result.exit_env(),
                        &mut |e| eval_in_exit_env(e, comp_result),
                    ),
                    Some(site) => settles_in_closure(
                        comp_result,
                        (site, bid),
                        &w.written,
                        w.slot,
                        &state_vals,
                        &members,
                        assigned.get_or_init(|| assigned_names(comp_result)),
                        &between,
                    ),
                };
                if settles {
                    return None;
                }
            }
            // One name at one site that writes several slots (`[setN,
            // setM].forEach((set) => set(x))`) names each by its slot's own
            // name: a message naming both `set` would say nothing of which.
            // An expression a message prints whole (`(a ? setN : setM)(1)`)
            // says it.
            let shared = !crate::ir::names::is_named_temp(&w.setter)
                && all.iter().any(|o| {
                    o.span == w.span
                        && o.setter == w.setter
                        && (o.owner, o.slot) != (w.owner, w.slot)
                });
            let slot_name = || {
                let slot = (w.owner.unwrap_or(component), w.slot);
                comp_result.calls.slot_name(slot).cloned()
            };
            let mut wording = Wording::of(w, comp_result, names);
            if let Some(name) = shared.then(slot_name).flatten() {
                wording.name = Some(names.name(&name).into_owned());
            }
            if let Some(at) = &w.dispatch {
                return Some(dispatch_row(ctx, w, &wording, at));
            }
            let setter = wording.setter();
            let handed = (!sync && !w.microtask)
                .then(|| wording.handed(w, w.owner.map(|p| result.display_name(p))))
                .flatten();
            if handed.is_some() && writes_model_slot(result, component, w) {
                return None;
            }
            let warned = is_warned(w.handover, ctx);
            let (rule_name, message) = match (w.owner, &wording.through, &handed) {
                (owner, _, _) if w.microtask => (
                    microtask_rule(owner),
                    microtask_message(
                        &wording,
                        owner.map(|p| result.display_name(p)).as_deref(),
                        &result.display_name(component),
                        "the render",
                    ),
                ),
                // Handed to code with no timing summary: the row of its site
                // (`group_hand_overs`).
                (_, _, Some(h)) => (
                    hand_over_rule(h),
                    hand_over_message(
                        std::slice::from_ref(h),
                        &result.display_name(component),
                        w.handover,
                        warned,
                    ),
                ),
                // A write in an accessor's body the render's read or write
                // runs (#337).
                (None, _, _) if sync && wording.accessor().is_some() => {
                    ("setter-in-render", sync_accessor_message(&wording))
                }
                (None, None, _) if sync => (
                    "setter-in-render",
                    format!(
                        "{setter} called directly in the render body, \
                         move this call into a useEffect or an event handler"
                    ),
                ),
                (None, Some(through), _) if sync => (
                    "setter-in-render",
                    format!(
                        "{setter} called in the render body through `{through}`, \
                         move this call into a useEffect or an event handler"
                    ),
                ),
                (None, _, _) => ("setter-in-render", unknown_accessor_message(&wording)),
                (Some(parent), through, _) if sync => (
                    "cross-setter-in-render",
                    format!(
                        "{} called during render of `{}`{}, which {}",
                        wording.of_parent(&result.display_name(parent)),
                        result.display_name(component),
                        through
                            .as_ref()
                            .map_or_else(String::new, |t| format!(" through `{t}`")),
                        match proof {
                            Some(_) => "triggers a parent re-render on every render",
                            None => {
                                "re-renders the parent whenever it stores a value the \
                                 parent's state does not hold"
                            }
                        }
                    ),
                ),
                (Some(parent), _, _) => (
                    "cross-setter-in-render",
                    cross_accessor_message(
                        &wording,
                        &result.display_name(parent),
                        &result.display_name(component),
                    ),
                ),
            };
            let mut d = row(rule_name, proof, handed, w.handover, warned, message);
            d = match w.owner {
                None => d.with_label(w.slot),
                Some(_) => d.with_var(w.setter.clone()),
            };
            if let Some(r) = w.span {
                d = d.with_range(r);
            }
            // Witness (ADR-019): the render-time setter call itself.
            d = d.with_step(
                wording.step(w),
                None,
                w.span,
                &ctx.names(&crate::rules::api::witness::fallback_name),
            );
            Some(d)
        };
        // Every site is judged: a setter whose render-pass site settles may
        // also be handed to a callee that runs it at any time. A slot is one
        // finding, its strongest site nothing clears (#285): the first of the
        // strongest level — a certified one if any (`if (c) setN(1);
        // setN(2)` loops on every render whatever `c`), a Warning over a
        // hand-over's Info — the synchronous ones first. First in the
        // source, not in the walk (#301).
        let mut rows = rows;
        rows.sort_by_key(|w| {
            (
                w.phase != WriterPhase::Render,
                w.span.is_none(),
                w.span.map(|r| (r.file, r.pos_key())),
            )
        });
        let mut out: Vec<((Option<ComponentId>, HookLabel), Diagnostic)> = Vec::new();
        for w in rows {
            let key = (w.owner, w.slot);
            let Some(d) = judge(w) else {
                continue;
            };
            match out.iter_mut().find(|(k, _)| *k == key) {
                None => out.push((key, d)),
                Some((_, kept)) if strength(&d) > strength(kept) => {
                    *kept = d;
                }
                Some(_) => {}
            }
        }
        out.into_iter().map(|(_, d)| d).collect()
    }

    /// The writes of a `useMemo` body (#249): it runs during render, each time
    /// the memo recomputes, so its writes are render-phase writes. Read off the
    /// writer relation, whose `Memo` rows are the body's synchronous writes.
    ///
    /// Error takes every conjunct: the memo is called on every render, it
    /// recomputes at every render — no deps list, or the written slot is an
    /// exact dep that every render-phase write of it moves (a new reference;
    /// a later `setS(s)` in the same pass undoes it) — and the write runs on
    /// every path of the body, through a name that is surely the setter
    /// (`block`). An empty list runs the body once per mount: one update,
    /// which settles — for a write of that run only; what the body hands on
    /// (a ⊤ row that is no accessor's, whose runs its reads claim, #337) is
    /// called whenever its receiver calls it, a later render included
    /// (#468). Anything else is a possible loop.
    fn memo_writes(&self, ctx: &RuleCtx, exit_dom: &ExitDominance) -> Vec<Diagnostic> {
        let (result, component) = (ctx.program(), ctx.component());
        let comp_result = &result.components[&component];
        let names = ctx.source_names();
        // The writes of this component's slots that may run in the render
        // pass, where the last one of a slot is what the re-render reads.
        let render_phase = |w: &&SlotWriter| {
            w.owner.is_none()
                && matches!(w.region, WriterRegion::Render | WriterRegion::Memo(_))
                && matches!(
                    w.phase,
                    WriterPhase::Render | WriterPhase::Memo | WriterPhase::Unknown
                )
        };
        comp_result
            .slot_writers
            .iter()
            .filter_map(|w| {
                // A write of the store is no setter's (ADR-046): the churn
                // graph carries it.
                let WriterRegion::Memo(memo) = w.region else {
                    return None;
                };
                if w.writes_store() {
                    return None;
                }
                // A deferred or handler row runs on another turn, but a
                // microtask's, which runs before the render that recomputed
                // the memo can be the last (#506); ⊤ may run in the memo's
                // own run, but a listener's, which every dispatch claims
                // where it is made (#402, #407).
                let sync = match w.phase {
                    WriterPhase::Memo => true,
                    WriterPhase::Unknown if crate::engine::setters::dispatch_claims(w) => {
                        return None;
                    }
                    WriterPhase::Unknown => false,
                    WriterPhase::Deferred if w.microtask => {
                        if microtask_settles(w, result, component) {
                            return None;
                        }
                        false
                    }
                    _ => return None,
                };
                let rerun = comp_result.rerun(memo);
                let handed_on = !sync && w.accessor.is_none() && !w.microtask;
                if !handed_on && rerun == Some(Rerun::MountOnly) {
                    return None;
                }
                let body = comp_result.hooks.iter().find_map(|h| match h {
                    HookEntry::Memo {
                        label, body_cfg, ..
                    } if *label == memo => Some(body_cfg),
                    _ => None,
                })?;
                let every_render = rerun == Some(Rerun::Always(Always::NoDeps))
                    || (w.owner.is_none()
                        && triggers_of(&comp_result.effect_triggers, memo)
                            .any(|t| t.exact && t.slot == (component, w.slot))
                        && comp_result
                            .slot_writers
                            .iter()
                            .filter(render_phase)
                            .filter(|o| o.slot == w.slot)
                            .all(|o| o.written.change == Change::Must));
                let called = comp_result
                    .hook_calls
                    .iter()
                    .find(|c| c.label == memo)
                    .is_some_and(|c| matches!(exit_dom.certify(c.block_id), MustResult::All(_)));
                let proof = (sync && every_render && called)
                    .then_some(w.block)
                    .flatten()
                    .and_then(|b| match must_dominates_all_exits(body, b) {
                        MustResult::All(c) => Some(c),
                        _ => None,
                    });
                let wording = Wording::of(w, comp_result, names);
                if let Some(at) = &w.dispatch {
                    return Some(dispatch_row(ctx, w, &wording, at));
                }
                let handed = (!sync && !w.microtask)
                    .then(|| wording.handed(w, w.owner.map(|p| result.display_name(p))))
                    .flatten();
                if handed.is_some() && writes_model_slot(result, component, w) {
                    return None;
                }
                let warned = is_warned(w.handover, ctx);
                let (rule_name, message) = match (w.owner, &handed) {
                    (owner, _) if w.microtask => (
                        microtask_rule(owner),
                        microtask_message(
                            &wording,
                            owner.map(|p| result.display_name(p)).as_deref(),
                            &result.display_name(component),
                            "a useMemo body",
                        ),
                    ),
                    (_, Some(h)) => (
                        hand_over_rule(h),
                        hand_over_message(
                            std::slice::from_ref(h),
                            &result.display_name(component),
                            w.handover,
                            warned,
                        ),
                    ),
                    (None, _) if sync => (
                        "setter-in-render",
                        format!(
                            "{} called in a useMemo body{}, which runs during render: \
                             move this call into a useEffect or an event handler",
                            wording.setter(),
                            wording
                                .through
                                .as_ref()
                                .map_or_else(String::new, |t| format!(" through `{t}`"))
                        ),
                    ),
                    (None, _) => ("setter-in-render", unknown_accessor_message(&wording)),
                    (Some(parent), _) if !sync => (
                        "cross-setter-in-render",
                        cross_accessor_message(
                            &wording,
                            &result.display_name(parent),
                            &result.display_name(component),
                        ),
                    ),
                    (Some(parent), _) => (
                        "cross-setter-in-render",
                        format!(
                            "{} called in a useMemo body{} during render of `{}`, which \
                             triggers a parent re-render",
                            wording.of_parent(&result.display_name(parent)),
                            wording
                                .through
                                .as_ref()
                                .map_or_else(String::new, |t| format!(" through `{t}`")),
                            result.display_name(component)
                        ),
                    ),
                };
                let mut d = row(rule_name, proof, handed, w.handover, warned, message);
                d = match w.owner {
                    None => d.with_label(w.slot),
                    Some(_) => d.with_var(w.setter.clone()),
                };
                if let Some(r) = w.span {
                    d = d.with_range(r);
                }
                d = d.with_step(
                    wording.step(w),
                    None,
                    w.span,
                    &ctx.names(&crate::rules::api::witness::fallback_name),
                );
                Some(d)
            })
            .collect()
    }
}

/// The `Unknown`-phase wording of a write in an accessor's body (#321): it
/// runs wherever its member is read or written, the render included.
fn unknown_accessor_message(wording: &Wording) -> String {
    let (accessor, verb) = wording.accessor().unwrap_or_default();
    format!(
        "{} is called{} in {accessor}. If the render {verb} it, this re-renders on \
         every render",
        wording.setter(),
        wording.through_link()
    )
}

/// The rule a microtask's write of the slot of `owner` is judged by.
fn microtask_rule(owner: Option<crate::ir::ComponentId>) -> &'static str {
    match owner {
        None => "setter-in-render",
        Some(_) => "cross-setter-in-render",
    }
}

/// A write on a microtask `scheduler` (the render of `component`, or one
/// of its `useMemo` bodies) schedules (#506): of the slot of `parent` when
/// that is not the component's own.
fn microtask_message(
    wording: &Wording,
    parent: Option<&str>,
    component: &str,
    scheduler: &str,
) -> String {
    let (setter, renders) = match parent {
        None => (
            wording.setter(),
            "this re-renders on every render".to_string(),
        ),
        Some(p) => (
            wording.of_parent(p),
            format!(
                "`{component}` re-renders its parent whenever it stores a value the parent's state does not hold"
            ),
        ),
    };
    format!(
        "{setter} is called{} in a promise continuation or a microtask {scheduler} schedules, \
         which runs before the render can be the last one: {renders}",
        wording.through_link(),
    )
}

/// The rows of `region` whose write runs on a microtask the region
/// schedules (#506), each a write the region causes at every run of it.
fn microtask_rows(
    comp: &crate::engine::AnalysisResult<crate::domains::StateValue>,
    region: WriterRegion,
) -> impl Iterator<Item = &SlotWriter> {
    comp.slot_writers
        .iter()
        .filter(move |w| w.region == region && w.microtask && !w.writes_store())
}

/// [`unknown_accessor_message`] for a write of the slot of `parent`, a
/// parent of `component`.
fn cross_accessor_message(wording: &Wording, parent: &str, component: &str) -> String {
    let (accessor, verb) = wording.accessor().unwrap_or_default();
    format!(
        "{} is called{} in {accessor}. If the render {verb} it, `{component}` \
         re-renders its parent on every render",
        wording.of_parent(parent),
        wording.through_link(),
    )
}

/// Is a hand-over to `handover` shown as a Warning in this run? Only one to
/// program code the analysis does not follow ([`Handover::Other`]) under
/// `warnUnfollowedHandOvers`: a package's code is never one.
fn is_warned(handover: Handover, ctx: &RuleCtx) -> bool {
    handover == Handover::Other && ctx.config().warn_unfollowed_hand_overs()
}

/// How strong a site's finding is, the order a slot keeps its strongest in:
/// the level it is shown at, except a hand-over to the program's code, which
/// is a Warning's strength whether or not `warnUnfollowedHandOvers` shows it
/// as one, so that the option moves no row's anchor.
fn strength(d: &Diagnostic) -> u8 {
    match d.handed_to {
        Some(Handover::Other) => crate::rules::Severity::Warning.rank(),
        _ => d.severity().rank(),
    }
}

/// A row of these two rules at its level, decided here alone: an Error from
/// a proof that the write runs on every render; for a hand-over (`handed`,
/// carried as the row's setter) an Info, or a Warning when `warned`
/// ([`is_warned`]); a Warning for a setter seen called during render. Code
/// the analysis does not see (a package's) and code of the program it does
/// not follow (a builtin it does not model, an unplaced heap object, a
/// cutoff) are both limits of the analysis, which is what Info means
/// (CLAUDE.md), behind `--info` and counted by the default output — the
/// user's decisions of 2026-11-24 (#394) and 2026-12-06 (#480). A cycle
/// through any such callee is still `infinite-loop`'s Warning.
fn row<E>(
    rule: &'static str,
    proof: Option<crate::rules::Certified<E>>,
    handed: Option<SetterRef>,
    handover: Handover,
    warned: bool,
    message: String,
) -> Diagnostic {
    match (proof, handed) {
        (Some(proof), None) => Diagnostic::error(rule, proof, message),
        (Some(proof), Some(setter)) => Diagnostic::error(rule, proof, message)
            .with_setter(setter)
            .with_handed_to(handover),
        (None, Some(setter)) => hand_over_row(rule, setter, handover, warned, message),
        (None, None) => Diagnostic::warn(rule, message),
    }
}

/// The write is one of a model of React's own hook into its own slot: the
/// program holds a function of React's, not a setter, and no setter name of
/// the program says what is handed over.
fn writes_model_slot(
    result: &crate::engine::ProgramAnalysisResult,
    component: crate::ir::ComponentId,
    w: &SlotWriter,
) -> bool {
    let owner = w.owner.unwrap_or(component);
    result.components[&owner]
        .hook_provenance
        .iter()
        .any(|p| p.internal && p.label == w.slot)
}

/// A row of `setter` handed, or whose dispatching call sits in code handed,
/// to code of `handover`: where a hand-over's level is decided, whichever
/// claim it carries (#480, #507). An Info, or a Warning when `warned`.
fn hand_over_row(
    rule: &'static str,
    setter: SetterRef,
    handover: Handover,
    warned: bool,
    message: String,
) -> Diagnostic {
    match warned {
        false => Diagnostic::info(rule, message),
        true => Diagnostic::warn(rule, message),
    }
    .with_setter(setter)
    .with_handed_to(handover)
}

/// The rule a hand-over row of `setter` belongs to: a parent's setter is
/// `cross-setter-in-render`'s.
fn hand_over_rule(setter: &SetterRef) -> &'static str {
    match setter.parent {
        None => "setter-in-render",
        Some(_) => "cross-setter-in-render",
    }
}

/// The wording of a hand-over row (#377). A ⊤ row is not a call in the
/// render body: the setters reached a callee the analyzer has no summary for
/// (`handleSubmit(cb)`, `composeEventHandlers(a, cb)`, a package's `<Button
/// onClick>`), so every phase is possible and the render pass is one of them.
/// Saying "called directly in the render body" of that row would state as
/// fact the one thing the walk could not establish. One setter is named as
/// a write's message names it; several are counted, and the first
/// [`SetterRef::NAMED`] listed (the row's `setters` holds them all). What
/// they went through is said once when they share it. `component` is the
/// component the rule runs on, which a parent's setter re-renders the
/// parent from. `handover` says whose code the setters went to: a package's
/// ([`Handover::Package`]) or the program's, which the message then says the
/// analysis does not follow; `warned`: the row is a Warning, which keeps the
/// sentence of a callee with no timing summary for the program's.
fn hand_over_message(
    setters: &[SetterRef],
    component: &str,
    handover: Handover,
    warned: bool,
) -> String {
    let through = setters.first().and_then(|s| s.through.as_ref());
    let shared = setters.iter().all(|s| s.through.as_ref() == through);
    let through = through.filter(|_| shared);
    let parents = setters.first().is_some_and(|s| s.parent.is_some());
    let (head, it, them, renders) = match setters {
        [s] => (
            match &s.parent {
                None => format!("{} is", setter_phrase(s.name.as_deref())),
                Some(p) => format!(
                    "{} is",
                    parent_setter_phrase(s.name.as_deref(), s.through.is_some(), p)
                ),
            },
            "it",
            "it",
            match parents {
                false => "this re-renders on every render".to_string(),
                true => format!("`{component}` re-renders its parent on every render"),
            },
        ),
        _ => (
            match parents {
                false => format!("{} setters are", setters.len()),
                true => format!("{} state setters of parent components are", setters.len()),
            },
            "one of them",
            "them",
            match parents {
                false => "this re-renders on every render".to_string(),
                true => format!("`{component}` re-renders that setter's parent on every render"),
            },
        ),
    };
    let list = match setters {
        [_] => String::new(),
        _ => {
            let named: Vec<String> = setters
                .iter()
                .take(SetterRef::NAMED)
                .map(|s| s.entry(!shared))
                .collect();
            let list = match (setters.len() - named.len(), named.split_last()) {
                (0, Some((last, init))) => format!("{} and {last}", init.join(", ")),
                (more, _) => format!("{} and {more} more", named.join(", ")),
            };
            format!(" ({list})")
        }
    };
    let via = || through.map_or_else(String::new, |t| format!("through `{t}` "));
    let (to, callee) = match (handover, warned) {
        (Handover::Other, true) => (
            format!(
                "to a callee{} with no timing summary",
                through.map_or_else(String::new, |t| format!(" through `{t}`,"))
            ),
            "callee",
        ),
        (Handover::Other, false) => (
            format!(
                "{}to code of the program the analysis does not follow",
                via()
            ),
            "code",
        ),
        (Handover::Package, _) => (
            format!("{}to package code the analysis does not see", via()),
            "code",
        ),
    };
    format!(
        "{head} handed {to}{list}. If that {callee} runs {it} during render, {renders}; if it \
         runs {them} only from event handlers, there is nothing to fix"
    )
}

/// "setter `setN`", or "a state setter" for a slot the source binds to no
/// name.
fn setter_phrase(name: Option<&str>) -> String {
    match name {
        Some(n) => format!("setter `{n}`"),
        None => "a state setter".to_string(),
    }
}

/// A parent's setter: the prop the component holds it by when the prop is
/// that setter (`through` is false), else the setter.
fn parent_setter_phrase(name: Option<&str>, through: bool, parent: &str) -> String {
    match (name, through) {
        (Some(n), false) => format!("prop `{n}` (a state setter of parent `{parent}`)"),
        _ => format!("{} of parent `{parent}`", setter_phrase(name)),
    }
}

/// The wording of a write in an accessor's body that a member read or write
/// of the render runs (#337): the render does what runs it.
fn sync_accessor_message(wording: &Wording) -> String {
    let (accessor, verb) = wording.accessor().unwrap_or_default();
    format!(
        "{} is called{} in {accessor}, and the render {verb} it: move this call into a \
         useEffect or an event handler",
        wording.setter(),
        wording.through_link()
    )
}

/// How a message names the setter a row writes through (D2,
/// [`SlotWriter::named`]): as the source spells it at the call when that is
/// the setter, else the slot's setter and what the write went through — an
/// object handed to a callee, a closure of another component. No message
/// calls a value that is not a setter one.
struct Wording {
    /// The setter's name, printed; `None` for a slot the source binds to no
    /// name.
    name: Option<String>,
    /// The same name, unprinted, for the witness step.
    raw: Option<Var>,
    /// What the write went through, printed, when that is not the setter.
    through: Option<String>,
    /// The accessor whose body the write sits in ([`SlotWriter::accessor`]).
    accessor: Option<crate::engine::setters::AccessorOf>,
}

impl Wording {
    fn of(
        w: &SlotWriter,
        comp: &crate::engine::AnalysisResult<StateValue>,
        names: &crate::ir::SourceNames,
    ) -> Self {
        let (raw, through) = w.named(&comp.calls, comp.component);
        Wording {
            name: raw.as_ref().map(|n| names.name(n).into_owned()),
            raw,
            through: through.map(|t| names.name(t).into_owned()),
            accessor: w.accessor.clone(),
        }
    }

    /// Where a write in an accessor's body runs (#321), and what the render
    /// does that would run it: "the getter of `p`, which runs at every read
    /// of `p`", "reads".
    fn accessor(&self) -> Option<(String, &'static str)> {
        use crate::ir::expr::Accessor;
        let (half, member) = self.accessor.as_ref()?;
        let (kind, act, verb) = match half {
            Accessor::Get => ("getter", "read", "reads"),
            Accessor::Set => ("setter", "write", "writes"),
        };
        let place = match member {
            Some(m) => format!("the {kind} of `{m}`, which runs at every {act} of `{m}`"),
            None => format!("a {kind} of a computed member, which runs at every {act} of it"),
        };
        Some((place, verb))
    }

    /// " through `payload`" when the write went through a value that is not
    /// the setter.
    fn through_link(&self) -> String {
        self.through
            .as_ref()
            .map_or_else(String::new, |t| format!(" through `{t}`"))
    }

    /// "setter `setN`", or "a state setter".
    fn setter(&self) -> String {
        setter_phrase(self.name.as_deref())
    }

    /// A parent's setter: the prop this component calls when the prop is
    /// that setter, else the setter.
    fn of_parent(&self, parent: &str) -> String {
        parent_setter_phrase(self.name.as_deref(), self.through.is_some(), parent)
    }

    /// The setter a hand-over row of `w` stands for (#377), `parent` the
    /// display name of the component whose slot it writes when that is not
    /// this one. `None` for a write in an accessor's body, which runs at a
    /// member's read or write and is no hand-over.
    fn handed(&self, w: &SlotWriter, parent: Option<String>) -> Option<SetterRef> {
        self.accessor.is_none().then(|| SetterRef {
            name: self.name.clone(),
            var: parent.as_ref().map(|_| w.setter.clone()),
            parent,
            through: self.through.clone(),
        })
    }

    /// The witness step of the row's call: a call of the setter, or, for a
    /// slot no name binds, a call of the value it went through.
    fn step(&self, w: &SlotWriter) -> crate::rules::Step {
        match &self.raw {
            Some(raw) => crate::rules::Step::Call {
                callee: raw.clone(),
                class: crate::rules::EffectClass::Setter,
            },
            None => crate::rules::Step::Call {
                callee: w.setter.clone(),
                class: crate::rules::EffectClass::Unknown,
            },
        }
    }
}

/// The rows of the writer relation this rule judges in the render: the
/// render's own writes of a component's slot that may run in its pass. A
/// `Handler`, `Deferred` or `Cleanup` row is a *proof* of no — a user event
/// or a known deferring registrar stands between the render pass and the
/// write. `Unknown` is ⊤ and stays: ⊤ includes the render pass (#130),
/// except a listener's, ⊤ only because the program dispatches events
/// (#219), whose writes every dispatch claims where it is made
/// ([`dispatch_claims`](crate::engine::setters::dispatch_claims), #407).
pub(crate) fn render_rows(
    comp: &crate::engine::AnalysisResult<crate::domains::StateValue>,
) -> impl Iterator<Item = &SlotWriter> {
    comp.slot_writers.iter().filter(|w| {
        w.region == WriterRegion::Render
            && !w.writes_store()
            && matches!(w.phase, WriterPhase::Render | WriterPhase::Unknown)
            && !crate::engine::setters::dispatch_claims(w)
    })
}

/// Every name some body of `comp` assigns (`x = …`): the render, its hook
/// bodies, every function nested in either.
fn assigned_names(
    comp: &crate::engine::AnalysisResult<crate::domains::StateValue>,
) -> HashSet<Var> {
    let mut out = HashSet::new();
    let roots =
        std::iter::once(&comp.render_cfg).chain(comp.hooks.iter().filter_map(HookEntry::body_cfg));
    for root in roots {
        let nested = crate::ir::bindings::nested_bodies(root);
        for body in std::iter::once(root).chain(nested.into_iter().map(|(_, b)| b)) {
            for stmt in body.blocks.values().flat_map(|b| &b.stmts) {
                if let Stmt::Assign { var, .. } = stmt {
                    out.insert(var.clone());
                }
            }
        }
    }
    out
}

/// The write storing `written` into slot `label` at block `block` of the
/// closure at `site`, which the render runs synchronously, settles: its
/// guards there die once the value sits in the slot
/// ([`converges_once_written`], #269).
///
/// The closure runs at its call, in the render, so what it captures is what
/// the render's names hold there. The env is the render's exit env, read only
/// where it is that: a name bound once and never assigned holds one value per
/// render (#314.2: a capture assigned between the closure's definition and
/// its call holds neither value), and the closure's own names — its
/// parameters, its locals — are its own. Every other name is ⊤, and so is
/// the slot path a name the closure rebinds would claim.
#[allow(clippy::too_many_arguments)]
fn settles_in_closure(
    comp: &crate::engine::AnalysisResult<crate::domains::StateValue>,
    (site, block): (crate::ir::types::ExprId, BlockId),
    written: &crate::engine::Written,
    label: HookLabel,
    slots: &HashMap<Var, crate::engine::guards::SlotPath>,
    members: &crate::engine::guards::MemberWrites<'_>,
    assigned: &HashSet<Var>,
    between: &Between<'_>,
) -> bool {
    let Some(body) = comp.calls.body(site) else {
        return false;
    };
    let Some(arg) = written.expr.as_ref() else {
        return false;
    };
    // Its parameters: the literal's, where the component writes it.
    let roots =
        std::iter::once(&comp.render_cfg).chain(comp.hooks.iter().filter_map(HookEntry::body_cfg));
    let Some(params) = roots
        .flat_map(crate::ir::bindings::nested_bodies)
        .find(|(_, b)| std::ptr::eq(*b, &**body))
        .map(|(params, _)| params)
    else {
        return false;
    };
    let own: HashSet<&str> = crate::ir::bindings::own_names(params, body).collect();
    let hidden = |v: &str| own.contains(v) || assigned.contains(v);
    let mut env = comp.exit_env();
    let mut read = HashSet::new();
    for b in body.blocks.values() {
        b.for_each_expr(&mut |e| crate::ir::free_vars::collect_used_vars(e, &mut read));
    }
    crate::ir::free_vars::collect_used_vars(arg, &mut read);
    read.extend(own.iter().map(|v| v.to_string()));
    for v in read.iter().filter(|v| hidden(v)) {
        env.forget(v);
    }
    let slots: HashMap<Var, crate::engine::guards::SlotPath> = slots
        .iter()
        .filter(|(v, _)| !hidden(v))
        .map(|(v, p)| (v.clone(), p.clone()))
        .collect();
    let value = |e: &Expr, heap: &mut crate::domains::stores::Heap| {
        crate::engine::eval::eval_in_stores(
            e,
            &env,
            comp.component,
            &comp.state_store,
            &comp.memo_store,
            heap,
        )
    };
    let mut heap = comp.heap.clone();
    let stored = written.stored_value(|e| value(e, &mut heap));
    converges_once_written(
        body,
        block,
        &slots,
        members,
        label,
        &stored,
        written.stored_expr(),
        &|e| between.holds(e, body, &|x| value(x, &mut comp.heap.clone())),
        &env,
        &mut |e| value(e, &mut heap),
    )
}

/// What a settling proof reads as held across the passes of the render loop
/// ([`Invariance::holds_between_passes`], #331).
struct Between<'a> {
    invariance: Invariance<'a>,
    render: &'a CFG,
    /// The slots a write that may run in a render pass writes.
    moving: &'a HashSet<HookLabel>,
    /// A name nothing in the component binds that holds: its props, a module
    /// constant.
    free: &'a dyn Fn(&str) -> bool,
}

impl Between<'_> {
    /// Does `e`, read in `body`, denote one value on every pass? `value`
    /// evaluates it where it is read.
    fn holds(&self, e: &Expr, body: &CFG, value: &dyn Fn(&Expr) -> StateValue) -> bool {
        self.invariance
            .holds_between_passes(e, body, self.render, self.free, self.moving, value)
    }
}

/// A write that may run in a render pass of the component whose slot it
/// writes: of a render or memo body, synchronously or at an unknown time.
fn in_render_pass(w: &SlotWriter) -> bool {
    matches!(w.region, WriterRegion::Render | WriterRegion::Memo(_))
        && matches!(
            w.phase,
            WriterPhase::Render | WriterPhase::Memo | WriterPhase::Unknown
        )
}

/// The slots of `component` some write that may run in a render pass writes:
/// its own, or another component's through a prop.
fn render_pass_slots(
    result: &crate::engine::ProgramAnalysisResult,
    component: crate::ir::ComponentId,
) -> HashSet<HookLabel> {
    result
        .components
        .iter()
        .flat_map(|(c, r)| {
            r.slot_writers.iter().filter(move |w| {
                in_render_pass(w) && w.owner.unwrap_or(*c) == component && !w.writes_store()
            })
        })
        .map(|w| w.slot)
        .collect()
}

/// The microtask write `w` (#506), an ordinary update React drops when it
/// stores what the slot holds (the eager bailout), settles: it stores the
/// slot's own content, or one value known in advance while no other write
/// that recurs at every render — in a render pass, or on a microtask a
/// render or a memo body schedules — may move the slot away from it. A
/// reducer's dispatch has no eager bailout: React renders the component to
/// run the reducer, and that render schedules the write again whatever the
/// reducer returns (#526). In a parent, that render hands the component
/// nothing new.
fn microtask_settles(
    w: &SlotWriter,
    result: &crate::engine::ProgramAnalysisResult,
    component: crate::ir::ComponentId,
) -> bool {
    let reduced = result.components[&component]
        .hooks
        .iter()
        .any(|h| matches!(h, HookEntry::State { label, reducer: Some(_), .. } if *label == w.slot));
    if w.owner.is_none() && reduced {
        return false;
    }
    let recurring = |o: &&SlotWriter| {
        o.slot == w.slot
            && (in_render_pass(o)
                || (o.microtask
                    && matches!(o.region, WriterRegion::Render | WriterRegion::Memo(_))))
    };
    let sole = || {
        let own = result.components[&component]
            .slot_writers
            .iter()
            .filter(|o| o.owner.is_none())
            .filter(recurring)
            .count();
        let others = result
            .components
            .iter()
            .filter(|(c, _)| **c != component)
            .flat_map(|(_, r)| &r.slot_writers)
            .filter(|o| o.owner == Some(component))
            .filter(recurring)
            .count();
        own == 1 && others == 0
    };
    match w.written.change {
        Change::Never => true,
        Change::Once => w.owner.is_none() && sole(),
        Change::May | Change::Must => false,
    }
}

/// Slot `label` of `component` has exactly one write that may run in a
/// render pass — of its own render or memo bodies, or of another component's
/// (a prop) — in the writer relation.
fn sole_render_writer(
    result: &crate::engine::ProgramAnalysisResult,
    component: crate::ir::ComponentId,
    label: HookLabel,
) -> bool {
    let render_pass = |w: &&SlotWriter| w.slot == label && in_render_pass(w);
    let own = result.components[&component]
        .slot_writers
        .iter()
        .filter(|w| w.owner.is_none())
        .filter(render_pass)
        .count();
    let others = result
        .components
        .iter()
        .filter(|(c, _)| **c != component)
        .flat_map(|(_, r)| &r.slot_writers)
        .filter(|w| w.owner == Some(component))
        .filter(render_pass)
        .count();
    own == 1 && others == 0
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        domains::{StateValue, StateValueTransfer},
        engine::{AnalysisResult, Config, ProgramAnalysisResult, analyze_component},
        ir::{
            cfg::{BasicBlock, CFG, Terminator},
            component::ComponentIR,
            expr::{BinOp, Expr, Prim},
            hooks::HookEntry,
            stmt::Stmt,
        },
        rules::{Rule, Severity},
    };

    fn prog(name: &str, r: &AnalysisResult<StateValue>) -> ProgramAnalysisResult {
        crate::test_support::prog(name, r.clone())
    }

    fn make_result(hooks: Vec<HookEntry>, render_stmts: Vec<Stmt>) -> AnalysisResult<StateValue> {
        AnalysisResult {
            hooks,
            ..crate::test_support::analysis_result(crate::test_support::single_block_cfg(
                render_stmts,
            ))
        }
    }

    fn handed(name: Option<&str>, parent: Option<&str>, through: Option<&str>) -> SetterRef {
        SetterRef {
            name: name.map(str::to_string),
            parent: parent.map(str::to_string),
            through: through.map(str::to_string),
            var: parent.map(|_| "onX".to_string()),
        }
    }

    #[test]
    fn a_hand_over_names_one_setter_as_a_write_does_and_counts_several() {
        // #377: one setter reads as the row of its write.
        assert_eq!(
            hand_over_message(
                &[handed(Some("setN"), Some("P"), None)],
                "C",
                Handover::Other,
                true
            ),
            "prop `setN` (a state setter of parent `P`) is handed to a callee with no timing \
             summary. If that callee runs it during render, `C` re-renders its parent on every \
             render; if it runs it only from event handlers, there is nothing to fix"
        );
        // To the program's code the analysis does not follow, the message says so.
        assert_eq!(
            hand_over_message(
                &[handed(Some("setN"), Some("P"), None)],
                "C",
                Handover::Other,
                false
            ),
            "prop `setN` (a state setter of parent `P`) is handed to code of the program the \
             analysis does not follow. If that code runs it during render, `C` re-renders its \
             parent on every render; if it runs it only from event handlers, there is nothing \
             to fix"
        );
        // To a package's code, the message says so.
        assert_eq!(
            hand_over_message(
                &[handed(Some("setN"), None, None)],
                "C",
                Handover::Package,
                false
            ),
            "setter `setN` is handed to package code the analysis does not see. If that code \
             runs it during render, this re-renders on every render; if it runs it only from \
             event handlers, there is nothing to fix"
        );
        // What they went through, said once when they share it.
        let shared = [
            handed(Some("setA"), None, Some("payload")),
            handed(None, None, Some("payload")),
        ];
        assert!(
            hand_over_message(&shared, "C", Handover::Other, true).starts_with(
                "2 setters are handed to a callee through `payload`, with no timing summary \
                 (`setA` and a state setter). If that callee runs one of them"
            ),
            "{}",
            hand_over_message(&shared, "C", Handover::Other, true)
        );
        assert!(
            hand_over_message(&shared, "C", Handover::Other, false).starts_with(
                "2 setters are handed through `payload` to code of the program the analysis \
                 does not follow (`setA` and a state setter). If that code runs one of them"
            ),
            "{}",
            hand_over_message(&shared, "C", Handover::Other, false)
        );
        assert!(
            hand_over_message(&shared, "C", Handover::Package, false).starts_with(
                "2 setters are handed through `payload` to package code the analysis does not \
                 see (`setA` and a state setter). If that code runs one of them"
            ),
            "{}",
            hand_over_message(&shared, "C", Handover::Package, false)
        );
        // Else on each, and past three, counted.
        let mixed = [
            handed(Some("setA"), Some("P"), Some("o")),
            handed(Some("setB"), Some("P"), None),
            handed(Some("setC"), Some("Q"), None),
            handed(Some("setD"), Some("Q"), None),
            handed(Some("setE"), Some("Q"), None),
        ];
        assert!(
            hand_over_message(&mixed, "C", Handover::Other, true).starts_with(
                "5 state setters of parent components are handed to a callee with no timing \
                 summary (`setA` of `P` through `o`, `setB` of `P`, `setC` of `Q` and 2 more). \
                 If that callee runs one of them during render, `C` re-renders that setter's \
                 parent on every render"
            ),
            "{}",
            hand_over_message(&mixed, "C", Handover::Other, true)
        );
    }

    #[test]
    fn no_setter_no_warning() {
        let result = make_result(vec![], vec![]);
        assert!(
            SetterInRender
                .check(&RuleCtx::new(&prog("C", &result), crate::test_support::C))
                .is_empty()
        );
    }

    #[test]
    fn setter_not_called_no_warning() {
        let render_stmts = vec![Stmt::Let {
            var: "setN".to_string(),
            rhs: Expr::StateSetter(0),
            span: None,
        }];
        let result = make_result(vec![], render_stmts);
        assert!(
            SetterInRender
                .check(&RuleCtx::new(&prog("C", &result), crate::test_support::C))
                .is_empty()
        );
    }

    #[test]
    fn via_analyze_component_count_plus_one_is_error() {
        // setCount(count + 1) directly in render body → Error (unconditional).
        let hooks = vec![HookEntry::State {
            label: 0,
            reducer: None,
            init: Expr::Lit(Prim::Int(0)),
            span: None,
        }];
        let render_stmts = vec![
            Stmt::Let {
                var: "count".to_string(),
                rhs: Expr::StateVal(0),
                span: None,
            },
            Stmt::Let {
                var: "setCount".to_string(),
                rhs: Expr::StateSetter(0),
                span: None,
            },
            Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setCount".to_string())),
                    args: vec![Expr::BinOp {
                        op: BinOp::Add,
                        lhs: Box::new(Expr::StateVal(0)),
                        rhs: Box::new(Expr::Lit(Prim::Int(1))),
                    }],
                },
                None,
            ),
        ];
        let mut blocks = std::collections::BTreeMap::new();
        blocks.insert(
            0,
            BasicBlock {
                id: 0,
                stmts: render_stmts,
                term: Terminator::Return(Expr::Lit(Prim::Unit), None),
            },
        );
        let comp = ComponentIR {
            file: std::path::PathBuf::new(),
            name: "Counter".to_string(),
            param: "props".to_string(),
            dom_props: Default::default(),
            render_cfg: CFG {
                entry: 0,
                blocks,
                edges: vec![],
                constructs: true,
            },
            hooks,
            hook_provenance: vec![],
            module_consts: Default::default(),
            ref_passing: Default::default(),
            rendered_only: false,
        };
        let result = analyze_component(comp, &StateValueTransfer, &Config::default());
        let diags =
            SetterInRender.check(&RuleCtx::new(&prog("Counter", &result), result.component));
        assert!(!diags.is_empty(), "setter in render body should warn");
        assert_eq!(diags[0].severity(), Severity::Error);
    }
}
