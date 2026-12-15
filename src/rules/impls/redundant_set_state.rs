use crate::rules::RuleCtx;
use std::collections::{HashMap, HashSet};

use crate::engine::setters::WriterRegion;
use crate::{
    domains::{AbstractDomain, AbstractEnv, MemoStore, StateStore, StateValue},
    ir::{cfg::CFG, expr::Expr, hooks::HookEntry, stmt::Stmt, types::HookLabel},
};

use crate::ir::ComponentId;
use crate::rules::{Diagnostic, Rule};

/// Fires when `setState` is called with the one value the state ever holds.
/// Checked in both render body and effect bodies.
/// Only fires when argument and current state are provably the same value
/// ([`StateValue::is_same_value`]).
pub struct RedundantSetState;

impl RedundantSetState {
    const NAME: &'static str = "redundant-set-state";
}

impl Rule for RedundantSetState {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    fn safe_check(&self, ctx: &RuleCtx) -> Option<crate::rules::SafeCheck> {
        let (result, component) = (ctx.program(), ctx.component());
        use crate::engine::HookKind;
        (crate::rules::has_hook_kind(result, component, HookKind::State)
            && crate::rules::has_hook_kind(result, component, HookKind::Effect))
        .then_some(crate::rules::SafeCheck {
            rule: Self::NAME,
            message: "no setState writes the value the state already holds",
        })
    }

    fn check(&self, ctx: &RuleCtx) -> Vec<Diagnostic> {
        let (result, component) = (ctx.program(), ctx.component());
        let result = &result.components[&component];
        let mut diags = Vec::new();
        // One scratch heap for the whole component — see
        // [`crate::engine::eval::Eval`].
        let mut scratch = result.heap.clone();

        // Slots whose value this rule has no standing to talk about (#92).
        //
        // "The state already holds this" is a claim about what the slot
        // contains when the write runs, and it is only ours to make when this
        // write is the whole story. Two things end that: a writer in another
        // region — a JSX-bound handler, a `useCallback` body, a `.then()`
        // continuation the effect kicked off — and a setter that left the
        // component at all, after which something we cannot see may write it.
        //
        // Both are may-facts used to *withhold*, so over-approximating costs a
        // warning instead of inventing one.
        let contested: HashSet<HookLabel> = {
            let mut regions: HashMap<HookLabel, WriterRegion> = HashMap::new();
            let mut multi: HashSet<HookLabel> = HashSet::new();
            for w in &result.slot_writers {
                if w.owner.is_some() {
                    continue; // a foreign label is the owner's (ADR-042 §2)
                }
                match regions.entry(w.slot) {
                    std::collections::hash_map::Entry::Vacant(e) => {
                        e.insert(w.region);
                    }
                    std::collections::hash_map::Entry::Occupied(e) => {
                        if *e.get() != w.region {
                            multi.insert(w.slot);
                        }
                    }
                }
            }
            let escaping = result.escaping_slots();
            regions
                .keys()
                .copied()
                .filter(|s| multi.contains(s) || escaping.contains(s))
                .collect()
        };
        let state_names = crate::rules::state_val_labels(&result.render_cfg);
        let name_of =
            |l: HookLabel| crate::rules::state_slot_name(l, ctx.source_names(), &state_names);
        let names = ctx.names(&name_of);

        // ── Render body ───────────────────────────────────────────────────────
        for (&block_id, block) in &result.render_cfg.blocks {
            let env = match result.block_states.get(&block_id) {
                Some(e) => e,
                None => continue,
            };
            check_setter_calls(
                result.component,
                &block.stmts,
                env,
                &result.state_store,
                &result.memo_store,
                &mut scratch,
                &contested,
                &names,
                &mut diags,
                &HashSet::new(),
            );
        }

        // ── Effect bodies ─────────────────────────────────────────────────────
        let env_exit = result.exit_env();

        for hook in &result.hooks {
            if let HookEntry::Effect {
                label: eff_label,
                body_cfg,
                ..
            } = hook
            {
                let prev_len = diags.len();
                check_cfg_for_redundant_sets(
                    result.component,
                    body_cfg,
                    &env_exit,
                    &result.state_store,
                    &result.memo_store,
                    &mut scratch,
                    &contested,
                    &names,
                    &mut diags,
                );
                if let Some(r) = result.effect_info.get(eff_label).and_then(|i| i.span) {
                    for d in &mut diags[prev_len..] {
                        if d.range.is_none() {
                            d.range = Some(r);
                        }
                    }
                }
            }
        }

        diags
    }
}

/// Scan all blocks of `cfg` for redundant setter calls.
/// Skips setters whose argument differs across calls (state-transition pattern).
#[allow(clippy::too_many_arguments)]
fn check_cfg_for_redundant_sets(
    component: ComponentId,
    cfg: &CFG,
    env: &AbstractEnv<StateValue>,
    state: &StateStore<StateValue>,
    memo: &MemoStore<StateValue>,
    heap: &mut crate::domains::Heap,
    contested: &HashSet<HookLabel>,
    names: &crate::rules::api::witness::Names,
    diags: &mut Vec<Diagnostic>,
) {
    let skip_labels = collect_transition_setters(component, cfg, env, state, memo, heap);
    for block in cfg.blocks.values() {
        check_setter_calls(
            component,
            &block.stmts,
            env,
            state,
            memo,
            heap,
            contested,
            names,
            diags,
            &skip_labels,
        );
    }
}

/// Returns setter labels whose argument value differs across calls in `cfg` (including nested FnLits).
fn collect_transition_setters(
    component: ComponentId,
    cfg: &CFG,
    env: &AbstractEnv<StateValue>,
    state: &StateStore<StateValue>,
    memo: &MemoStore<StateValue>,
    heap: &mut crate::domains::Heap,
) -> HashSet<HookLabel> {
    // per label: (first seen arg value, has seen a different value)
    let mut tracker: HashMap<HookLabel, (StateValue, bool)> = HashMap::new();
    cfg.for_each_expr(&mut |e| {
        collect_setter_vals_in_expr(component, e, env, state, memo, heap, &mut tracker)
    });
    tracker
        .into_iter()
        .filter(|(_, (_, diverged))| *diverged)
        .map(|(l, _)| l)
        .collect()
}

fn collect_setter_vals_in_expr(
    component: ComponentId,
    expr: &Expr,
    env: &AbstractEnv<StateValue>,
    state: &StateStore<StateValue>,
    memo: &MemoStore<StateValue>,
    heap: &mut crate::domains::Heap,
    tracker: &mut HashMap<HookLabel, (StateValue, bool)>,
) {
    match expr {
        Expr::Call { fn_, args, .. } => {
            if let Expr::Var(name) = fn_.as_ref()
                && let Some(labels) = env.setter_labels(name)
            {
                let arg_val = args
                    .first()
                    .map(|a| crate::rules::eval_in_stores(a, env, component, state, memo, heap))
                    .unwrap_or(StateValue::top());
                for &label in labels {
                    match tracker.entry(label) {
                        std::collections::hash_map::Entry::Vacant(e) => {
                            e.insert((arg_val.clone(), false));
                        }
                        std::collections::hash_map::Entry::Occupied(mut e) => {
                            if e.get().0 != arg_val {
                                e.get_mut().1 = true;
                            }
                        }
                    }
                }
            }
            expr.for_each_child(&mut |c| {
                collect_setter_vals_in_expr(component, c, env, state, memo, heap, tracker)
            });
        }
        Expr::FnLit { body_cfg, .. } => {
            body_cfg.for_each_expr(&mut |e| {
                collect_setter_vals_in_expr(component, e, env, state, memo, heap, tracker)
            });
        }
        other => {
            other.for_each_child(&mut |c| {
                collect_setter_vals_in_expr(component, c, env, state, memo, heap, tracker)
            });
        }
    }
}

/// Check a list of statements for `setState(stable)` when state is already stable.
#[allow(clippy::too_many_arguments)]
fn check_setter_calls(
    component: ComponentId,
    stmts: &[Stmt],
    env: &AbstractEnv<StateValue>,
    state: &StateStore<StateValue>,
    memo: &MemoStore<StateValue>,
    heap: &mut crate::domains::Heap,
    contested: &HashSet<HookLabel>,
    names: &crate::rules::api::witness::Names,
    diags: &mut Vec<Diagnostic>,
    skip_labels: &HashSet<HookLabel>,
) {
    for stmt in stmts {
        if let Stmt::ExprStmt(Expr::Call { fn_, args, .. }, call_span) = stmt
            && let Expr::Var(name) = fn_.as_ref()
            && let Some(label) = env.setter_label(name)
        {
            if skip_labels.contains(&label) || contested.contains(&label) {
                continue;
            }

            let arg_val = args
                .first()
                .map(|a| crate::rules::eval_in_stores(a, env, component, state, memo, heap))
                .unwrap_or(StateValue::top());

            let current_val = state.get(label);

            // Equality, not stability: two stable references are not the
            // same reference (#179).
            if arg_val.is_same_value(&current_val) {
                diags.push(
                    Diagnostic::warn(
                        "redundant-set-state",
                        format!(
                            "state {} is set to a stable value it already holds, so the update is \
                             redundant",
                            names.slot(label)
                        ),
                    )
                    .with_label(label)
                    // Witness (ADR-019): the write provably stores what the
                    // state already holds.
                    .with_step(
                        crate::rules::Step::Write {
                            slot: label,
                            value: crate::rules::ValueClass::SameAsCurrent,
                        },
                        Some(label),
                        *call_span,
                        names,
                    ),
                );
            }
        }
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::hooks::{DepsArg, DepsList};
    use crate::{
        domains::{
            Interval, Stability, StateValue,
            stores::{AbstractEnv, StateStore},
        },
        engine::{AnalysisResult, ProgramAnalysisResult},
        ir::{
            cfg::{BasicBlock, CFG, Terminator},
            expr::{Expr, Prim},
            stmt::Stmt,
            types::HookLabel,
        },
        rules::Rule,
    };
    use std::collections::HashMap;

    fn prog(r: &AnalysisResult<StateValue>) -> ProgramAnalysisResult {
        crate::test_support::prog("C", r.clone())
    }

    fn make_result(
        render_blocks: Vec<(u32, Vec<Stmt>)>,
        env_bindings: Vec<(&str, StateValue, Option<HookLabel>)>,
        state_values: Vec<(HookLabel, StateValue)>,
    ) -> AnalysisResult<StateValue> {
        let mut blocks = std::collections::BTreeMap::new();
        for (id, stmts) in render_blocks {
            let id = id as usize;
            blocks.insert(
                id,
                BasicBlock {
                    id,
                    stmts,
                    term: Terminator::Return(Expr::Lit(Prim::Unit), None),
                },
            );
        }
        let render_cfg = CFG {
            entry: 0,
            blocks,
            edges: vec![],
            constructs: true,
        };

        let mut env = AbstractEnv::<StateValue>::new();
        for (name, val, setter) in &env_bindings {
            env.extend((*name).to_string(), val.clone());
            if let Some(label) = setter {
                env.bind_setter((*name).to_string(), *label);
            }
        }
        let mut block_states = HashMap::new();
        block_states.insert(0usize, env);

        let mut state_store = StateStore::new();
        for (label, val) in state_values {
            state_store.update(label, val);
        }

        AnalysisResult {
            state_store,
            block_states,
            ..crate::test_support::analysis_result(render_cfg)
        }
    }

    #[test]
    fn stable_arg_stable_state_warns() {
        // setN(42) 42 is a point interval (stable), state is a point interval → redundant
        let stmts = vec![
            Stmt::Let {
                var: "setN".to_string(),
                rhs: Expr::StateSetter(0),
                span: None,
            },
            Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setN".to_string())),
                    args: vec![Expr::Lit(Prim::Int(42))],
                },
                None,
            ),
        ];
        let result = make_result(
            vec![(0, stmts)],
            vec![("setN", StateValue::reference(Stability::Stable), Some(0))],
            vec![(0, StateValue::number(Interval::point(42.0)))],
        );
        let diags = RedundantSetState.check(&RuleCtx::new(&prog(&result), crate::test_support::C));
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].hook_label, Some(0));
    }

    #[test]
    fn other_point_than_the_state_no_warning() {
        // setN(42) while the state is the point 7: a change, not a redundancy.
        let stmts = vec![
            Stmt::Let {
                var: "setN".to_string(),
                rhs: Expr::StateSetter(0),
                span: None,
            },
            Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setN".to_string())),
                    args: vec![Expr::Lit(Prim::Int(42))],
                },
                None,
            ),
        ];
        let result = make_result(
            vec![(0, stmts)],
            vec![("setN", StateValue::reference(Stability::Stable), Some(0))],
            vec![(0, StateValue::number(Interval::point(7.0)))],
        );
        assert!(
            RedundantSetState
                .check(&RuleCtx::new(&prog(&result), crate::test_support::C))
                .is_empty()
        );
    }

    #[test]
    fn unstable_arg_no_warning() {
        // setN({}) → Reference(Unstable) → not stable → no warning
        let stmts = vec![
            Stmt::Let {
                var: "setN".to_string(),
                rhs: Expr::StateSetter(0),
                span: None,
            },
            Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setN".to_string())),
                    args: vec![Expr::ObjectLit {
                        id: crate::ir::types::ExprId(0),
                        fields: vec![],
                    }],
                },
                None,
            ),
        ];
        let result = make_result(
            vec![(0, stmts)],
            vec![("setN", StateValue::reference(Stability::Stable), Some(0))],
            vec![(0, StateValue::reference(Stability::Stable))],
        );
        assert!(
            RedundantSetState
                .check(&RuleCtx::new(&prog(&result), crate::test_support::C))
                .is_empty()
        );
    }

    #[test]
    fn stable_arg_unstable_state_no_warning() {
        // state is Reference(Unstable) → not stable → no warning
        let stmts = vec![
            Stmt::Let {
                var: "setN".to_string(),
                rhs: Expr::StateSetter(0),
                span: None,
            },
            Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setN".to_string())),
                    args: vec![Expr::Lit(Prim::Int(42))],
                },
                None,
            ),
        ];
        let result = make_result(
            vec![(0, stmts)],
            vec![("setN", StateValue::reference(Stability::Stable), Some(0))],
            vec![(0, StateValue::reference(Stability::PerRender))],
        );
        assert!(
            RedundantSetState
                .check(&RuleCtx::new(&prog(&result), crate::test_support::C))
                .is_empty()
        );
    }

    #[test]
    fn non_setter_call_no_warning() {
        let stmts = vec![Stmt::ExprStmt(
            Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::Var("doSomething".to_string())),
                args: vec![Expr::Lit(Prim::Int(1))],
            },
            None,
        )];
        let result = make_result(vec![(0, stmts)], vec![], vec![]);
        assert!(
            RedundantSetState
                .check(&RuleCtx::new(&prog(&result), crate::test_support::C))
                .is_empty()
        );
    }

    #[test]
    fn two_stable_references_no_warning() {
        // `useState(A)` then `setV(B)`: both stable, never the same object
        // (#179).
        let stmts = vec![
            Stmt::Let {
                var: "setV".to_string(),
                rhs: Expr::StateSetter(0),
                span: None,
            },
            Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setV".to_string())),
                    args: vec![Expr::Var("B".to_string())],
                },
                None,
            ),
        ];
        let result = make_result(
            vec![(0, stmts)],
            vec![
                ("setV", StateValue::reference(Stability::Stable), Some(0)),
                ("B", StateValue::reference(Stability::Stable), None),
            ],
            vec![(0, StateValue::reference(Stability::Stable))],
        );
        assert!(
            RedundantSetState
                .check(&RuleCtx::new(&prog(&result), crate::test_support::C))
                .is_empty()
        );
    }

    fn make_result_with_effect(
        render_stmts: Vec<Stmt>,
        effect_stmts: Vec<Stmt>,
        env_bindings: Vec<(&str, StateValue, Option<HookLabel>)>,
        state_values: Vec<(HookLabel, StateValue)>,
    ) -> AnalysisResult<StateValue> {
        use crate::ir::hooks::HookEntry;

        let render_cfg = crate::test_support::single_block_cfg(render_stmts);

        let mut env = AbstractEnv::<StateValue>::new();
        for (name, val, setter) in &env_bindings {
            env.extend((*name).to_string(), val.clone());
            if let Some(label) = setter {
                env.bind_setter((*name).to_string(), *label);
            }
        }
        let mut block_states = HashMap::new();
        block_states.insert(0usize, env);

        let eff_cfg = crate::test_support::single_block_cfg(effect_stmts);

        let mut state_store = StateStore::new();
        for (label, val) in state_values {
            state_store.update(label, val);
        }

        AnalysisResult {
            state_store,
            block_states,
            hooks: vec![HookEntry::Effect {
                label: 1,
                body_cfg: eff_cfg,
                deps: DepsArg::List(DepsList::exact(vec![])),
                span: None,
                host_ref: false,
            }],
            ..crate::test_support::analysis_result(render_cfg)
        }
    }

    #[test]
    fn effect_stable_setter_stable_state_warns() {
        // useEffect(() => { setN(42) }, []) state already stable
        let render_stmts = vec![Stmt::Let {
            var: "setN".to_string(),
            rhs: Expr::StateSetter(0),
            span: None,
        }];
        let effect_stmts = vec![Stmt::ExprStmt(
            Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::Var("setN".to_string())),
                args: vec![Expr::Lit(Prim::Int(42))],
            },
            None,
        )];
        let result = make_result_with_effect(
            render_stmts,
            effect_stmts,
            vec![("setN", StateValue::reference(Stability::Stable), Some(0))],
            vec![(0, StateValue::number(Interval::point(42.0)))],
        );
        let diags = RedundantSetState.check(&RuleCtx::new(&prog(&result), crate::test_support::C));
        assert_eq!(diags.len(), 1, "effect body setter should be checked");
        assert_eq!(diags[0].hook_label, Some(0));
    }

    #[test]
    fn effect_unstable_arg_no_warning() {
        // useEffect(() => { setN({}) }, []) arg unstable → no warning
        let render_stmts = vec![Stmt::Let {
            var: "setN".to_string(),
            rhs: Expr::StateSetter(0),
            span: None,
        }];
        let effect_stmts = vec![Stmt::ExprStmt(
            Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::Var("setN".to_string())),
                args: vec![Expr::ObjectLit {
                    id: crate::ir::types::ExprId(0),
                    fields: vec![],
                }],
            },
            None,
        )];
        let result = make_result_with_effect(
            render_stmts,
            effect_stmts,
            vec![("setN", StateValue::reference(Stability::Stable), Some(0))],
            vec![(0, StateValue::reference(Stability::Stable))],
        );
        assert!(
            RedundantSetState
                .check(&RuleCtx::new(&prog(&result), crate::test_support::C))
                .is_empty()
        );
    }

    #[test]
    fn effect_unknown_arg_no_warning() {
        // setN(someCall()) → Top → not stable → no warning
        let render_stmts = vec![Stmt::Let {
            var: "setN".to_string(),
            rhs: Expr::StateSetter(0),
            span: None,
        }];
        let effect_stmts = vec![Stmt::ExprStmt(
            Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::Var("setN".to_string())),
                args: vec![Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("fetchData".to_string())),
                    args: vec![],
                }],
            },
            None,
        )];
        let result = make_result_with_effect(
            render_stmts,
            effect_stmts,
            vec![("setN", StateValue::reference(Stability::Stable), Some(0))],
            vec![(0, StateValue::reference(Stability::Stable))],
        );
        assert!(
            RedundantSetState
                .check(&RuleCtx::new(&prog(&result), crate::test_support::C))
                .is_empty()
        );
    }
}
