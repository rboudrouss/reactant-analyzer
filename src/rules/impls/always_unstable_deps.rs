use std::collections::BTreeSet;

use crate::rules::RuleCtx;
use crate::{
    engine::{HookKind, ProgramAnalysisResult, fresh_deps, fresh_deps_when_object},
    ir::{
        ComponentId,
        expr::Expr,
        hooks::{DepsList, HookEntry},
    },
};

use crate::rules::{Diagnostic, Rule};

/// Fires when **at least one** dep in a `useEffect`/`useMemo`/`useCallback` deps
/// array is a freshly-allocated **reference** (object/array/function literal).
/// React compares deps with `Object.is`, so a single new-identity-every-render
/// dep defeats the whole array — the hook re-runs on every render no matter how
/// stable the other deps are. A neighbouring stable dep does *not* rescue it.
///
/// Only reference-typed deps qualify: a primitive dep (number/bool/string) is
/// value-compared and never causes a spurious re-render — even when its abstract
/// value spans a wide interval (e.g. a `useState` counter converged to
/// `[0, 10]`). Treating a wide numeric interval as "unstable" would conflate
/// fixpoint value-variance with referential newness and false-positive on the
/// canonical `[count]` dep. `Top` (precision lost) stays silent to avoid FPs.
///
/// Distinct from `InfiniteLoop`: that rule covers only `useEffect` setting state
/// (an actual render loop); this one also catches broken memoization in
/// `useMemo`/`useCallback`, where an unstable dep wastes work rather than looping.
///
/// Skipped when: deps array is empty (mount-only), no dep is an unstable
/// reference, or there is no deps array at all.
pub struct AlwaysUnstableDeps;

impl AlwaysUnstableDeps {
    const NAME: &'static str = "always-unstable-deps";
}

impl Rule for AlwaysUnstableDeps {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    fn safe_check(&self, ctx: &RuleCtx) -> Option<crate::rules::SafeCheck> {
        let (result, component) = (ctx.program(), ctx.component());
        // Applicable when some hook declared a non-empty deps array to defeat.
        result
            .components
            .get(&component)
            .is_some_and(|c| {
                c.effect_info
                    .values()
                    .any(|e| !e.declared_deps().is_empty())
            })
            .then_some(crate::rules::SafeCheck {
                rule: Self::NAME,
                message: "no deps array is defeated by an always-fresh reference",
            })
    }

    fn check(&self, ctx: &RuleCtx) -> Vec<Diagnostic> {
        let (program, component) = (ctx.program(), ctx.component());
        let result = &program.components[&component];
        let mut diags = Vec::new();
        let names = ctx.source_names();
        let fmt_deps = |deps: &[&Expr]| fmt_deps(deps, names);
        let fresh = fresh_deps(result);
        let fresh_when_object = fresh_deps_when_object(result);

        for hook in &result.hooks {
            let (label, deps, kind, span) = match hook {
                // React's call of a host `ref` has no deps list of the
                // source's (#412).
                HookEntry::Effect {
                    label,
                    deps,
                    span,
                    host_ref: false,
                    ..
                } => (*label, deps, HookKind::Effect, *span),
                HookEntry::Memo {
                    label, deps, span, ..
                } => (*label, deps, HookKind::Memo, *span),
                HookEntry::Callback {
                    label, deps, span, ..
                } => (*label, deps, HookKind::Callback, *span),
                _ => continue,
            };
            let Some(deps_ref) = deps.list().map(DepsList::as_slice) else {
                continue;
            };

            if deps_ref.is_empty() {
                continue;
            }

            // Fresh wherever the component renders, or else through the
            // elements under which it is (#175): those are named.
            let (indices, via) = indices_and_via(
                fresh.get(&label),
                program.call_graph.fresh_through(component, label),
                program,
            );
            // Then the deps that are a new reference wherever they hold an
            // object (`a?.map(f)`): the same cost at every render where the
            // value exists, said as such.
            let (when_object, via_object) = indices_and_via(
                fresh_when_object.get(&label),
                program
                    .call_graph
                    .fresh_when_object_through(component, label),
                program,
            );
            let pick = |is: &BTreeSet<usize>, skip: &BTreeSet<usize>| -> Vec<&Expr> {
                is.difference(skip)
                    .filter_map(|i| deps_ref.get(*i))
                    .collect()
            };
            let unstable = pick(&indices, &BTreeSet::new());
            let when_object = pick(&when_object, &indices);

            let word = crate::rules::hook_kind_word(kind);
            let when = |via: &str| {
                if via.is_empty() {
                    String::new()
                } else {
                    format!(" when {via} renders it")
                }
            };
            let object_clause = |deps: &[&Expr]| {
                format!(
                    "{}, a new reference at every render{} where it holds an object",
                    fmt_deps(deps),
                    when(&via_object)
                )
            };
            let message = match (unstable.is_empty(), when_object.is_empty()) {
                (true, true) => continue,
                (false, also) => format!(
                    "this {word} depends on {what}, a new reference every \
                     render{when}, so `Object.is` always differs and the {word} \
                     re-runs on every render regardless of the other deps{rest}",
                    what = fmt_deps(&unstable),
                    when = when(&via),
                    rest = if also {
                        String::new()
                    } else {
                        format!("; it also depends on {}", object_clause(&when_object))
                    },
                ),
                (true, false) => format!(
                    "this {word} depends on {}, so the {word} re-runs at each such \
                     render regardless of the other deps",
                    object_clause(&when_object)
                ),
            };
            let unstable: Vec<&Expr> = unstable.into_iter().chain(when_object).collect();
            let mut d = Diagnostic::warn("always-unstable-deps", message).with_label(label);
            if let Some(r) = span {
                d = d.with_range(r);
            }
            // Witness (ADR-019): where each unstable dep's identity comes
            // from — the binding it flows through, and the call/resolution
            // that mints a fresh reference.
            for dep in &unstable {
                d = d.with_notes(crate::rules::api::witness::chase_value(
                    &result.render_cfg,
                    dep,
                    &program.function_registry,
                    &result.file,
                    &ctx.names(&crate::rules::api::witness::fallback_name),
                ));
            }
            diags.push(d);
        }

        diags
    }
}

/// The deps a fact holds for: the component's own, or else those it holds
/// for through the elements that render it, with those elements named.
fn indices_and_via(
    own: Option<&BTreeSet<usize>>,
    through: std::collections::BTreeMap<usize, BTreeSet<ComponentId>>,
    program: &ProgramAnalysisResult,
) -> (BTreeSet<usize>, String) {
    match own {
        Some(own) => (own.clone(), String::new()),
        None => {
            let parents: BTreeSet<ComponentId> = through.values().flatten().copied().collect();
            (
                through.into_keys().collect(),
                crate::rules::parent_elements(program, &parents),
            )
        }
    }
}

/// Name the offending dependencies, never their positions (#118).
///
/// A position in `elems` stops being a position in the source array the moment
/// lowering drops an elision or flattens a spread, so `[a, , { k: 1 }]` used to
/// report "index 1" for an object the author wrote third. The expression is
/// what the reader can actually find.
fn fmt_deps(deps: &[&Expr], source: &crate::ir::SourceNames) -> String {
    let mut names: Vec<String> = deps
        .iter()
        .map(|d| format!("`{}`", source.describe(d)))
        .collect();
    names.dedup();
    match names.as_slice() {
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        [] => "nothing".to_string(),
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::hooks::{Arity, DepsArg, DepsList};
    use crate::{
        domains::{AbstractEnv, StateValueTransfer},
        engine::{Config, ProgramAnalysisResult, analyze_component},
        ir::{
            cfg::{BasicBlock, CFG, Terminator},
            component::ComponentIR,
            expr::{Expr, Prim},
            hooks::HookEntry,
            stmt::Stmt,
            types::ExprId,
        },
        rules::Rule,
    };
    use std::sync::Arc;

    fn prog(
        r: &crate::engine::AnalysisResult<crate::domains::StateValue>,
    ) -> ProgramAnalysisResult {
        crate::test_support::prog("C", r.clone())
    }

    fn empty_cfg() -> CFG {
        crate::test_support::single_block_cfg(vec![])
    }

    fn component(hooks: Vec<HookEntry>, render_stmts: Vec<Stmt>) -> ComponentIR {
        let mut blocks = std::collections::BTreeMap::new();
        blocks.insert(
            0,
            BasicBlock {
                id: 0,
                stmts: render_stmts,
                term: Terminator::Return(Expr::Lit(Prim::Unit), None),
            },
        );
        ComponentIR {
            file: std::path::PathBuf::new(),
            name: "C".to_string(),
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
        }
    }

    #[test]
    fn effect_with_inline_object_literal_dep_warns() {
        // useEffect(() => {}, [{}])
        let hooks = vec![HookEntry::Effect {
            label: 0,
            body_cfg: empty_cfg(),
            deps: DepsArg::List(DepsList::exact(vec![Expr::ObjectLit {
                id: ExprId(0),
                fields: vec![],
            }])),
            span: None,
            host_ref: false,
        }];
        let comp = component(hooks, vec![]);
        let result = analyze_component(comp, &StateValueTransfer, &Config::default());
        let diags = AlwaysUnstableDeps.check(&RuleCtx::new(&prog(&result), crate::test_support::C));
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].rule, "always-unstable-deps");
        assert_eq!(diags[0].hook_label, Some(0));
    }

    #[test]
    fn effect_with_inline_arrow_dep_warns() {
        // useEffect(() => {}, [() => 0])
        let hooks = vec![HookEntry::Effect {
            label: 0,
            body_cfg: empty_cfg(),
            deps: DepsArg::List(DepsList::exact(vec![Expr::FnLit {
                id: ExprId(0),
                params: vec![],
                body_cfg: Arc::new(empty_cfg()),
            }])),
            span: None,
            host_ref: false,
        }];
        let comp = component(hooks, vec![]);
        let result = analyze_component(comp, &StateValueTransfer, &Config::default());
        let diags = AlwaysUnstableDeps.check(&RuleCtx::new(&prog(&result), crate::test_support::C));
        assert_eq!(diags.len(), 1);
    }

    #[test]
    fn effect_with_stable_dep_no_warning() {
        // useEffect(() => {}, [42])  -- stable point literal
        let hooks = vec![HookEntry::Effect {
            label: 0,
            body_cfg: empty_cfg(),
            deps: DepsArg::List(DepsList::exact(vec![Expr::Lit(Prim::Int(42))])),
            span: None,
            host_ref: false,
        }];
        let comp = component(hooks, vec![]);
        let result = analyze_component(comp, &StateValueTransfer, &Config::default());
        assert!(
            AlwaysUnstableDeps
                .check(&RuleCtx::new(&prog(&result), crate::test_support::C))
                .is_empty()
        );
    }

    #[test]
    fn effect_empty_deps_no_warning() {
        // useEffect(() => {}, [])  -- empty → mount-only, not "always unstable"
        let hooks = vec![HookEntry::Effect {
            label: 0,
            body_cfg: empty_cfg(),
            deps: DepsArg::List(DepsList::exact(vec![])),
            span: None,
            host_ref: false,
        }];
        let comp = component(hooks, vec![]);
        let result = analyze_component(comp, &StateValueTransfer, &Config::default());
        assert!(
            AlwaysUnstableDeps
                .check(&RuleCtx::new(&prog(&result), crate::test_support::C))
                .is_empty()
        );
    }

    #[test]
    fn effect_no_deps_no_warning() {
        // useEffect(() => {}) no deps array at all
        let hooks = vec![HookEntry::Effect {
            label: 0,
            body_cfg: empty_cfg(),
            deps: DepsArg::Absent,
            span: None,
            host_ref: false,
        }];
        let comp = component(hooks, vec![]);
        let result = analyze_component(comp, &StateValueTransfer, &Config::default());
        assert!(
            AlwaysUnstableDeps
                .check(&RuleCtx::new(&prog(&result), crate::test_support::C))
                .is_empty()
        );
    }

    #[test]
    fn effect_mixed_deps_one_unstable_warns() {
        // useEffect(() => {}, [{}, 42]) the stable `42` does NOT rescue the
        // fresh-object dep `Object.is` still differs every render.
        let hooks = vec![HookEntry::Effect {
            label: 0,
            body_cfg: empty_cfg(),
            deps: DepsArg::List(DepsList::exact(vec![
                Expr::ObjectLit {
                    id: ExprId(0),
                    fields: vec![],
                },
                Expr::Lit(Prim::Int(42)),
            ])),
            span: None,
            host_ref: false,
        }];
        let comp = component(hooks, vec![]);
        let result = analyze_component(comp, &StateValueTransfer, &Config::default());
        let diags = AlwaysUnstableDeps.check(&RuleCtx::new(&prog(&result), crate::test_support::C));
        assert_eq!(diags.len(), 1, "one unstable ref dep must fire");
        // The message names the dependency, not its position: an index into
        // `elems` stops being an index into the source array once lowering
        // drops an elision or flattens a spread (#118).
        assert!(
            diags[0].message.contains("`{…}`"),
            "message should name the object literal: {}",
            diags[0].message
        );
        assert!(
            !diags[0].message.contains("index"),
            "no positions in the message: {}",
            diags[0].message
        );
    }

    #[test]
    fn effect_all_stable_deps_no_warning() {
        // useEffect(() => {}, [42, true]) all primitives, value-compared → skip.
        let hooks = vec![HookEntry::Effect {
            label: 0,
            body_cfg: empty_cfg(),
            deps: DepsArg::List(DepsList::exact(vec![
                Expr::Lit(Prim::Int(42)),
                Expr::Lit(Prim::Bool(true)),
            ])),
            span: None,
            host_ref: false,
        }];
        let comp = component(hooks, vec![]);
        let result = analyze_component(comp, &StateValueTransfer, &Config::default());
        assert!(
            AlwaysUnstableDeps
                .check(&RuleCtx::new(&prog(&result), crate::test_support::C))
                .is_empty()
        );
    }

    #[test]
    fn memo_with_inline_object_dep_warns() {
        let hooks = vec![HookEntry::Memo {
            label: 0,
            body_cfg: empty_cfg(),
            deps: DepsArg::List(DepsList::exact(vec![Expr::ObjectLit {
                id: ExprId(0),
                fields: vec![],
            }])),
            span: None,
        }];
        let comp = component(hooks, vec![]);
        let result = analyze_component(comp, &StateValueTransfer, &Config::default());
        let diags = AlwaysUnstableDeps.check(&RuleCtx::new(&prog(&result), crate::test_support::C));
        assert_eq!(diags.len(), 1);
        assert!(
            diags[0].message.contains("memo"),
            "message should mention memo: {}",
            diags[0].message
        );
    }

    #[test]
    fn wide_numeric_state_dep_not_flagged() {
        // Regression: a `useState` value converged to a wide interval (`[0, 10]`)
        // is value-compared by `Object.is`, not a fresh reference each render, so
        // `[count]` must NOT be flagged — even though its abstract value is a
        // non-point (formerly "unstable") interval.
        use crate::domains::{Interval, StateStore, StateValue, stores::MemoStore};
        let env = AbstractEnv::<StateValue>::default();
        let mut state = StateStore::<StateValue>::bottom();
        state.update(
            0,
            StateValue::number(Interval {
                lo: 0.0,
                hi: 10.0,
                is_int: true,
                may_neg_zero: false,
            }),
        );
        let memo = MemoStore::<StateValue>::new();
        assert!(
            !crate::engine::dep_is_fresh(
                crate::test_support::C,
                &Expr::StateVal(0),
                &env,
                &state,
                &memo,
                &mut crate::domains::Heap::new(),
            ),
            "wide numeric state dep must not count as unstable"
        );
    }

    #[test]
    fn unstable_reference_dep_still_flagged() {
        // Sanity: a fresh object literal still qualifies.
        use crate::domains::{StateStore, StateValue, stores::MemoStore};
        let env = AbstractEnv::<StateValue>::default();
        let state = StateStore::<StateValue>::bottom();
        let memo = MemoStore::<StateValue>::new();
        assert!(crate::engine::dep_is_fresh(
            crate::test_support::C,
            &Expr::ObjectLit {
                id: ExprId(0),
                fields: vec![]
            },
            &env,
            &state,
            &memo,
            &mut crate::domains::Heap::new(),
        ));
    }

    #[test]
    fn callback_with_inline_array_dep_warns() {
        // useCallback(fn, [[]])
        let hooks = vec![HookEntry::Callback {
            label: 0,
            body_cfg: empty_cfg(),
            params: vec![],
            literal: true,
            deps: DepsArg::List(DepsList::exact(vec![Expr::ArrayLit {
                id: ExprId(0),
                elems: vec![],
                arity: Arity::Exact(0),
                spread_at: vec![],
            }])),
            span: None,
        }];
        let comp = component(hooks, vec![]);
        let result = analyze_component(comp, &StateValueTransfer, &Config::default());
        let diags = AlwaysUnstableDeps.check(&RuleCtx::new(&prog(&result), crate::test_support::C));
        assert_eq!(diags.len(), 1);
        assert!(
            diags[0].message.contains("callback"),
            "message should mention callback: {}",
            diags[0].message
        );
    }
}
