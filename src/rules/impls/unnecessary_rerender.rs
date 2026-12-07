use crate::rules::RuleCtx;
use std::collections::HashMap;

use crate::{
    domains::{AbstractDomain, AbstractEnv, BoolVal, MemoStore, StateStore, StateValue},
    engine::{setters::WriterRegion, written::SiteEnvs},
    ir::{
        expr::Expr,
        hooks::{Arity, HookEntry},
        stmt::Stmt,
        types::HookLabel,
    },
};

use crate::rules::{Diagnostic, Rule, all_setter_labels, state_slot_name, state_val_labels};

/// Fires when a mount-only effect (`deps: []`) sets a state to a stable constant
/// that differs from the state's init value.
///
/// Pattern: `const [x, setX] = useState(A); useEffect(() => { setX(B) }, [])`
/// where A ≠ B and both are stable constants.  On first mount the component renders
/// with A, the effect fires, sets x to B, and triggers one extra rerender.
/// That rerender is unnecessary if B could simply be the init value.
pub struct UnnecessaryRerender;

impl UnnecessaryRerender {
    const NAME: &'static str = "unnecessary-rerender";
}

impl Rule for UnnecessaryRerender {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    fn safe_check(&self, ctx: &RuleCtx) -> Option<crate::rules::SafeCheck> {
        let (result, component) = (ctx.program(), ctx.component());
        use crate::engine::HookKind;
        // Needs a state slot and a mount-only (`deps: []`) effect to overwrite it.
        result
            .components
            .get(&component)
            .is_some_and(|c| {
                c.hook_calls.iter().any(|h| h.kind == HookKind::State)
                    && c.effect_info
                        .values()
                        .any(|e| e.kind == HookKind::Effect && e.deps_arity() == Some(0))
            })
            .then_some(crate::rules::SafeCheck {
                rule: Self::NAME,
                message: "no mount effect overwrites its initial state",
            })
    }

    fn check(&self, ctx: &RuleCtx) -> Vec<Diagnostic> {
        let (result, component) = (ctx.program(), ctx.component());
        let result = &result.components[&component];
        let empty_env = AbstractEnv::bottom();
        let empty_state = StateStore::bottom();
        let empty_memo = MemoStore::new();

        let init_values: HashMap<HookLabel, StateValue> = result
            .hooks
            .iter()
            .filter_map(|h| {
                if let HookEntry::State { label, init, .. } = h {
                    // Mount-time init eval: empty stores + empty heap, NOT the
                    // converged bundle; the heap of the same program (#334).
                    let val = crate::rules::eval_in_stores(
                        init,
                        &empty_env,
                        result.component,
                        &empty_state,
                        &empty_memo,
                        &mut result.heap.blank(),
                    );
                    Some((*label, val))
                } else {
                    None
                }
            })
            .collect();

        // Setter var → state labels, through every alias a body of the
        // component writes (#284): utility inlining binds a setter param via
        // an alias `let setter = setX` inside the effect body, so a spliced
        // `setter(B)` is still a call to the underlying state setter.
        let setters = all_setter_labels(result);
        let state_names = state_val_labels(&result.render_cfg);
        let exit = result.exit_env();
        let envs = SiteEnvs::of(result, &exit);

        let mut diags = Vec::new();

        for hook in &result.hooks {
            let HookEntry::Effect {
                label: eff_label,
                body_cfg,
                deps,
                host_ref: false,
                ..
            } = hook
            else {
                continue;
            };
            if deps.list().map(|l| l.arity) != Some(Arity::Exact(0)) {
                continue; // only mount-only effects (deps = [])
            }
            let eff_span = result.effect_info.get(eff_label).and_then(|i| i.span);

            // Order-independent scan: any const setter call anywhere in a
            // mount-only effect forces the extra render, so a flat pass over
            // every block suffices (no need for control-flow ordering).
            for block in body_cfg.blocks.values() {
                for (i, stmt) in block.stmts.iter().enumerate() {
                    let Stmt::ExprStmt(Expr::Call { fn_, args, .. }, _) = stmt else {
                        continue;
                    };
                    let Expr::Var(setter_name) = fn_.as_ref() else {
                        continue;
                    };

                    // A name bound to several setters (#202) writes one of
                    // them: each is a possible extra render. Which setters
                    // the name holds at the call is the converged env's
                    // answer when it is certain: the name table keeps every
                    // setter the name is ever bound to, a rebinding
                    // included (#327).
                    let at_call = envs.eval(
                        WriterRegion::Effect(*eff_label),
                        body_cfg,
                        Some((block.id, i)),
                        fn_,
                        &|_| false,
                    );
                    let targets: Vec<HookLabel> = match at_call.surely_setter() {
                        true => at_call
                            .setters()
                            .into_iter()
                            .filter(|(owner, _)| *owner == result.component)
                            .map(|(_, label)| label)
                            .collect(),
                        false => setters.targets(setter_name).collect(),
                    };
                    for state_label in targets {
                        let Some(init_val) = init_values.get(&state_label) else {
                            continue;
                        };
                        if !init_val.is_stable() {
                            continue;
                        }

                        let arg_val = args
                            .first()
                            .map(|a| {
                                use crate::rules::ConvergedEval;
                                result.eval_in(&empty_env, a)
                            })
                            .unwrap_or(StateValue::top());

                        if !arg_val.is_stable() {
                            continue;
                        }
                        if arg_val == *init_val {
                            continue; // same as init → redundant-set-state, not this rule
                        }

                        // SSR mount-flag idiom: `useState(false)` flipped to
                        // `true` on mount (hasMounted/isClient/isHydrated). The
                        // extra render is the point — the server/hydration pass
                        // must see `false` — so "initialise with the target
                        // value" would break hydration. Keep the warning (the
                        // idiom has a modern replacement) but give advice that
                        // doesn't break the component.
                        let is_mount_flag = *init_val == StateValue::boolean(BoolVal::False)
                            && arg_val == StateValue::boolean(BoolVal::True);

                        let message = if is_mount_flag {
                            format!(
                                "mount-only effect flips state {} from `false` to `true`. \
                             The SSR mount-flag idiom costs one extra rerender on every \
                             mount; prefer `useSyncExternalStore` for client detection",
                                state_slot_name(state_label, ctx.source_names(), &state_names)
                            )
                        } else {
                            format!(
                                "mount-only effect sets state {} to a constant \
                             different from its initial value, which costs one extra rerender on mount; \
                             consider initialising directly with the target value",
                                state_slot_name(state_label, ctx.source_names(), &state_names)
                            )
                        };
                        let mut d = Diagnostic::warn("unnecessary-rerender", message)
                            .with_label(state_label);
                        if let Some(r) = eff_span {
                            d = d.with_range(r);
                        }
                        // Witness (ADR-019): the mount-effect write that overrides
                        // the initial value.
                        d = d.with_step(
                            crate::rules::Step::Write {
                                slot: state_label,
                                value: crate::rules::ValueClass::Unknown,
                            },
                            Some(*eff_label),
                            eff_span,
                            &ctx.names(&|l| state_slot_name(l, ctx.source_names(), &state_names)),
                        );
                        diags.push(d);
                    }
                }
            }
        }

        diags
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::hooks::{DepsArg, DepsList};
    use crate::{
        domains::StateValueTransfer,
        engine::{Config, ProgramAnalysisResult, analyze_component},
        ir::{
            cfg::CFG,
            component::ComponentIR,
            expr::{Expr, Prim},
            hooks::HookEntry,
            stmt::Stmt,
        },
        rules::Rule,
    };

    fn prog(
        r: &crate::engine::AnalysisResult<crate::domains::StateValue>,
    ) -> ProgramAnalysisResult {
        crate::test_support::prog("C", r.clone())
    }

    fn effect_cfg(stmts: Vec<Stmt>) -> CFG {
        crate::test_support::single_block_cfg(stmts)
    }

    fn component_with(init: Expr, effect_stmts: Vec<Stmt>, deps: DepsArg) -> ComponentIR {
        let hooks = vec![
            HookEntry::State {
                label: 0,
                reducer: None,
                init,
                span: None,
            },
            HookEntry::Effect {
                label: 1,
                body_cfg: effect_cfg(effect_stmts),
                deps,
                span: None,
                host_ref: false,
            },
        ];
        let render_stmts = vec![
            Stmt::Let {
                var: "x".to_string(),
                rhs: Expr::StateVal(0),
                span: None,
            },
            Stmt::Let {
                var: "setX".to_string(),
                rhs: Expr::StateSetter(0),
                span: None,
            },
        ];
        ComponentIR {
            file: std::path::PathBuf::new(),
            name: "C".to_string(),
            param: "props".to_string(),
            dom_props: Default::default(),
            render_cfg: crate::test_support::single_block_cfg(render_stmts),
            hooks,
            hook_provenance: vec![],
            module_consts: Default::default(),
            ref_passing: Default::default(),
            rendered_only: false,
        }
    }

    #[test]
    fn mount_only_effect_different_constant_warns() {
        // useState("light"), useEffect(() => { setX("dark") }, [])
        let eff_stmts = vec![Stmt::ExprStmt(
            Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::Var("setX".to_string())),
                args: vec![Expr::Lit(Prim::String("dark".into()))],
            },
            None,
        )];
        let comp = component_with(
            Expr::Lit(Prim::String("light".into())),
            eff_stmts,
            DepsArg::List(DepsList::exact(vec![])),
        );
        let result = analyze_component(comp, &StateValueTransfer, &Config::default());
        let diags =
            UnnecessaryRerender.check(&RuleCtx::new(&prog(&result), crate::test_support::C));
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].rule, "unnecessary-rerender");
        assert_eq!(diags[0].hook_label, Some(0));
    }

    #[test]
    fn aliased_setter_via_inlining_warns() {
        // After utility inlining: useEffect(() => { let setter = setX; setter("dark") }, [])
        // The setter is reached through an alias `let setter = setX` (param binding).
        let eff_stmts = vec![
            Stmt::Let {
                var: "setter".to_string(),
                rhs: Expr::Var("setX".to_string()),
                span: None,
            },
            Stmt::ExprStmt(
                Expr::Call {
                    id: crate::ir::expr::SYNTHETIC_CALL,
                    fn_: Box::new(Expr::Var("setter".to_string())),
                    args: vec![Expr::Lit(Prim::String("dark".into()))],
                },
                None,
            ),
        ];
        let comp = component_with(
            Expr::Lit(Prim::String("light".into())),
            eff_stmts,
            DepsArg::List(DepsList::exact(vec![])),
        );
        let result = analyze_component(comp, &StateValueTransfer, &Config::default());
        let diags =
            UnnecessaryRerender.check(&RuleCtx::new(&prog(&result), crate::test_support::C));
        assert_eq!(diags.len(), 1, "aliased setter should still warn");
        assert_eq!(diags[0].hook_label, Some(0));
    }

    #[test]
    fn mount_only_effect_same_constant_no_warning() {
        // useState("light"), useEffect(() => { setX("light") }, []) → redundant, not this rule
        let eff_stmts = vec![Stmt::ExprStmt(
            Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::Var("setX".to_string())),
                args: vec![Expr::Lit(Prim::String("light".into()))],
            },
            None,
        )];
        let comp = component_with(
            Expr::Lit(Prim::String("light".into())),
            eff_stmts,
            DepsArg::List(DepsList::exact(vec![])),
        );
        let result = analyze_component(comp, &StateValueTransfer, &Config::default());
        assert!(
            UnnecessaryRerender
                .check(&RuleCtx::new(&prog(&result), crate::test_support::C))
                .is_empty()
        );
    }

    #[test]
    fn non_mount_effect_no_warning() {
        // deps: DepsArg::Absent = runs every render not a mount-only effect
        let eff_stmts = vec![Stmt::ExprStmt(
            Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::Var("setX".to_string())),
                args: vec![Expr::Lit(Prim::String("dark".into()))],
            },
            None,
        )];
        let comp = component_with(
            Expr::Lit(Prim::String("light".into())),
            eff_stmts,
            DepsArg::Absent,
        );
        let result = analyze_component(comp, &StateValueTransfer, &Config::default());
        assert!(
            UnnecessaryRerender
                .check(&RuleCtx::new(&prog(&result), crate::test_support::C))
                .is_empty()
        );
    }

    #[test]
    fn mount_flag_idiom_gets_ssr_advice() {
        // useState(false) → setX(true) on mount: the SSR mount-flag idiom.
        // Warns, but with useSyncExternalStore advice — NOT "initialise with
        // the target value", which would break hydration.
        let eff_stmts = vec![Stmt::ExprStmt(
            Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::Var("setX".to_string())),
                args: vec![Expr::Lit(Prim::Bool(true))],
            },
            None,
        )];
        let comp = component_with(
            Expr::Lit(Prim::Bool(false)),
            eff_stmts,
            DepsArg::List(DepsList::exact(vec![])),
        );
        let result = analyze_component(comp, &StateValueTransfer, &Config::default());
        let diags =
            UnnecessaryRerender.check(&RuleCtx::new(&prog(&result), crate::test_support::C));
        assert_eq!(diags.len(), 1);
        assert!(
            diags[0].message.contains("useSyncExternalStore"),
            "mount-flag idiom must get the SSR advice: {}",
            diags[0].message
        );
        assert!(
            !diags[0].message.contains("initialising directly"),
            "must not suggest the hydration-breaking fix: {}",
            diags[0].message
        );
    }

    #[test]
    fn reverse_bool_flip_keeps_generic_advice() {
        // useState(true) → setX(false): not the mount-flag idiom (hydration
        // gating needs false-first) — generic message stays.
        let eff_stmts = vec![Stmt::ExprStmt(
            Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::Var("setX".to_string())),
                args: vec![Expr::Lit(Prim::Bool(false))],
            },
            None,
        )];
        let comp = component_with(
            Expr::Lit(Prim::Bool(true)),
            eff_stmts,
            DepsArg::List(DepsList::exact(vec![])),
        );
        let result = analyze_component(comp, &StateValueTransfer, &Config::default());
        let diags =
            UnnecessaryRerender.check(&RuleCtx::new(&prog(&result), crate::test_support::C));
        assert_eq!(diags.len(), 1);
        assert!(
            diags[0].message.contains("initialising directly"),
            "true→false flip keeps the generic advice: {}",
            diags[0].message
        );
    }

    #[test]
    fn mount_only_effect_number_different_warns() {
        // useState(0), useEffect(() => { setX(42) }, [])
        let eff_stmts = vec![Stmt::ExprStmt(
            Expr::Call {
                id: crate::ir::expr::SYNTHETIC_CALL,
                fn_: Box::new(Expr::Var("setX".to_string())),
                args: vec![Expr::Lit(Prim::Int(42))],
            },
            None,
        )];
        let comp = component_with(
            Expr::Lit(Prim::Int(0)),
            eff_stmts,
            DepsArg::List(DepsList::exact(vec![])),
        );
        let result = analyze_component(comp, &StateValueTransfer, &Config::default());
        assert!(
            !UnnecessaryRerender
                .check(&RuleCtx::new(&prog(&result), crate::test_support::C))
                .is_empty()
        );
    }
}
