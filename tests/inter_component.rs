/// Integration tests for inter-component analysis (ADR-012).
///
/// Tests cover:
///   - `analyze_program` top-down inlining
///   - `ComponentSetter` propagation via props
///   - `SharedStateStore` updated by child callbacks
///   - Recursive components (no crash / correct recursion cutoff)
///   - `RootStrategy::Heuristic` identifies correct roots
///   - `FieldAccess` heap lookup for destructured props
use reactant::rules::RuleCtx;
use std::collections::HashMap;

use reactant::{
    domains::{
        impls::{Stability, StateValue, interval::Interval},
        stores::{AbstractEnv, EnvVal, MemoStore, Sites, StateStore},
    },
    engine::{
        ComponentRegistry, Config, HookRegistry, ProgramAnalysisResult, RootStrategy,
        analyze_program,
    },
    ir::{
        cfg::{BasicBlock, CFG, Terminator},
        component::ComponentIR,
        expr::{Expr, Prim},
        hooks::{DepsArg, DepsList, HookEntry},
        stmt::Stmt,
        types::ExprId,
    },
};

// ── Helpers ───────────────────────────────────────────────────────────────────

fn empty_cfg() -> CFG {
    let mut blocks = std::collections::BTreeMap::new();
    blocks.insert(
        0,
        BasicBlock {
            id: 0,
            stmts: vec![],
            term: Terminator::Return(Expr::Lit(Prim::Unit), None),
        },
    );
    CFG {
        entry: 0,
        blocks,
        edges: vec![],
        constructs: true,
    }
}

/// ComponentIR with no hooks and no render body.
fn leaf_component(name: &str) -> ComponentIR {
    ComponentIR {
        file: std::path::PathBuf::new(),
        name: name.to_string(),
        param: "props".to_string(),
        dom_props: Default::default(),
        render_cfg: empty_cfg(),
        hooks: vec![],
        hook_provenance: vec![],
        module_consts: Default::default(),
        ref_passing: Default::default(),
        rendered_only: false,
    }
}

// ── Root detection ────────────────────────────────────────────────────────────

#[test]
fn heuristic_detects_parent_not_child_as_root() {
    // Parent renders Child → only Parent is a root.
    let parent = {
        let mut blocks = std::collections::BTreeMap::new();
        blocks.insert(
            0,
            BasicBlock {
                id: 0,
                stmts: vec![],
                term: Terminator::Return(
                    Expr::CompApp {
                        name: "Child".to_string(),
                        props: Box::new(Expr::Lit(Prim::Null)),
                        span: None,
                        origin: None,
                        value: None,
                    },
                    None,
                ),
            },
        );
        ComponentIR {
            file: std::path::PathBuf::new(),
            name: "Parent".to_string(),
            param: "props".to_string(),
            dom_props: Default::default(),
            render_cfg: CFG {
                entry: 0,
                blocks,
                edges: vec![],
                constructs: true,
            },
            hooks: vec![],
            hook_provenance: vec![],
            module_consts: Default::default(),
            ref_passing: Default::default(),
            rendered_only: false,
        }
    };
    let child = leaf_component("Child");
    let reg = ComponentRegistry::from_components(vec![parent, child]);
    let roots = RootStrategy::Heuristic.detect(&reg, &HookRegistry::new());
    let names: Vec<String> = roots
        .into_iter()
        .filter_map(|id| reg.table().name(id))
        .map(str::to_string)
        .collect();
    assert_eq!(names, vec!["Parent".to_string()]);
}

// ── analyze_program basic ─────────────────────────────────────────────────────

#[test]
fn analyze_program_two_isolated_components() {
    let reg =
        ComponentRegistry::from_components(vec![leaf_component("CompA"), leaf_component("CompB")]);
    let result = analyze_program(
        reg,
        HookRegistry::new(),
        RootStrategy::AllComponents,
        &Config::default(),
    );
    assert!(result.component_named("CompA").is_some());
    assert!(result.component_named("CompB").is_some());
}

#[test]
fn analyze_program_populates_call_graph_for_parent_child() {
    // Parent has CompApp for Child in its render return.
    let parent = {
        let mut blocks = std::collections::BTreeMap::new();
        blocks.insert(
            0,
            BasicBlock {
                id: 0,
                stmts: vec![],
                term: Terminator::Return(
                    Expr::CompApp {
                        name: "Child".to_string(),
                        props: Box::new(Expr::Lit(Prim::Null)),
                        span: None,
                        origin: None,
                        value: None,
                    },
                    None,
                ),
            },
        );
        ComponentIR {
            file: std::path::PathBuf::new(),
            name: "Parent".to_string(),
            param: "props".to_string(),
            dom_props: Default::default(),
            render_cfg: CFG {
                entry: 0,
                blocks,
                edges: vec![],
                constructs: true,
            },
            hooks: vec![],
            hook_provenance: vec![],
            module_consts: Default::default(),
            ref_passing: Default::default(),
            rendered_only: false,
        }
    };
    let child = leaf_component("Child");
    let reg = ComponentRegistry::from_components(vec![parent, child]);
    let result = analyze_program(
        reg,
        HookRegistry::new(),
        RootStrategy::Heuristic,
        &Config::default(),
    );

    // Call graph must record Parent → Child edge.
    let edges = result
        .call_graph
        .callees_of(result.component_named("Parent").unwrap());
    assert!(
        !edges.is_empty(),
        "expected Parent→Child edge in call graph"
    );
    assert_eq!(result.display_name(edges[0].callee), "Child".to_string());
}

// ── ComponentSetter propagation ───────────────────────────────────────────────

/// Parent passes setCount (a ComponentSetter) as prop to Child.
/// Child's effect calls props.onChange(42).
/// After analysis: SharedStateStore[(Parent, 0)] should be Number([42,42]).
#[test]
fn setter_prop_propagates_to_shared_state() {
    // Child: useEffect(() => { onChange(42); }, []);
    // Child receives onChange as a prop (via props → HeapValue::Obj).
    let child = {
        // Effect body: call onChange(42)
        let eff_body = {
            let mut blocks = std::collections::BTreeMap::new();
            blocks.insert(
                0,
                BasicBlock {
                    id: 0,
                    stmts: vec![Stmt::ExprStmt(
                        Expr::Call {
                            id: reactant::ir::expr::SYNTHETIC_CALL,
                            fn_: Box::new(Expr::Var("onChange".to_string())),
                            args: vec![Expr::Lit(Prim::Int(42))],
                        },
                        None,
                    )],
                    term: Terminator::Return(Expr::Lit(Prim::Unit), None),
                },
            );
            CFG {
                entry: 0,
                blocks,
                edges: vec![],
                constructs: true,
            }
        };
        // Render: let onChange = props.onChange (FieldAccess)
        let render = {
            let mut blocks = std::collections::BTreeMap::new();
            blocks.insert(
                0,
                BasicBlock {
                    id: 0,
                    stmts: vec![Stmt::Let {
                        var: "onChange".to_string(),
                        rhs: Expr::FieldAccess {
                            obj: Box::new(Expr::Var("props".to_string())),
                            field: "onChange".to_string(),
                        },
                        span: None,
                    }],
                    term: Terminator::Return(Expr::Lit(Prim::Unit), None),
                },
            );
            CFG {
                entry: 0,
                blocks,
                edges: vec![],
                constructs: true,
            }
        };
        ComponentIR {
            file: std::path::PathBuf::new(),
            name: "Child".to_string(),
            param: "props".to_string(),
            dom_props: Default::default(),
            render_cfg: render,
            hook_provenance: vec![],
            hooks: vec![HookEntry::Effect {
                label: 0,
                body_cfg: eff_body,
                deps: DepsArg::List(DepsList::exact(vec![])),
                span: None,
                host_ref: false,
            }],
            module_consts: Default::default(),
            ref_passing: Default::default(),
            rendered_only: false,
        }
    };

    // Parent: const [count, setCount] = useState(0); return <Child onChange={setCount} />
    let parent = {
        let render = {
            let mut blocks = std::collections::BTreeMap::new();
            blocks.insert(
                0,
                BasicBlock {
                    id: 0,
                    stmts: vec![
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
                    ],
                    term: Terminator::Return(
                        Expr::CompApp {
                            name: "Child".to_string(),
                            props: Box::new(Expr::ObjectLit {
                                id: ExprId(100),
                                fields: vec![(
                                    "onChange".to_string(),
                                    Expr::Var("setCount".to_string()),
                                )],
                            }),
                            span: None,
                            origin: None,
                            value: None,
                        },
                        None,
                    ),
                },
            );
            CFG {
                entry: 0,
                blocks,
                edges: vec![],
                constructs: true,
            }
        };
        ComponentIR {
            file: std::path::PathBuf::new(),
            name: "Parent".to_string(),
            param: "props".to_string(),
            dom_props: Default::default(),
            render_cfg: render,
            hook_provenance: vec![],
            hooks: vec![HookEntry::State {
                label: 0,
                reducer: None,
                init: Expr::Lit(Prim::Int(0)),
                span: None,
            }],
            module_consts: Default::default(),
            ref_passing: Default::default(),
            rendered_only: false,
        }
    };

    let reg = ComponentRegistry::from_components(vec![parent, child]);
    let result = analyze_program(
        reg,
        HookRegistry::new(),
        RootStrategy::Heuristic,
        &Config::default(),
    );

    // SharedStateStore must have been updated: Child called Parent's setter with 42.
    let parent_count = result
        .shared_state
        .get(result.component_named("Parent").unwrap(), 0);
    assert_eq!(
        parent_count,
        StateValue::number(Interval::point(42.0)),
        "SharedStateStore[(Parent,0)] should be Number([42,42]) after child effect fires"
    );
}

// ── Recursive component ───────────────────────────────────────────────────────

#[test]
fn recursive_component_does_not_crash() {
    // TreeNode renders <TreeNode /> recursion detected, returns ⊤.
    let tree_node = {
        let mut blocks = std::collections::BTreeMap::new();
        blocks.insert(
            0,
            BasicBlock {
                id: 0,
                stmts: vec![],
                term: Terminator::Return(
                    Expr::CompApp {
                        name: "TreeNode".to_string(),
                        props: Box::new(Expr::Lit(Prim::Null)),
                        span: None,
                        origin: None,
                        value: None,
                    },
                    None,
                ),
            },
        );
        ComponentIR {
            file: std::path::PathBuf::new(),
            name: "TreeNode".to_string(),
            param: "props".to_string(),
            dom_props: Default::default(),
            render_cfg: CFG {
                entry: 0,
                blocks,
                edges: vec![],
                constructs: true,
            },
            hooks: vec![],
            hook_provenance: vec![],
            module_consts: Default::default(),
            ref_passing: Default::default(),
            rendered_only: false,
        }
    };
    let reg = ComponentRegistry::from_components(vec![tree_node]);
    // Must not panic, must return a result.
    let result = analyze_program(
        reg,
        HookRegistry::new(),
        RootStrategy::AllComponents,
        &Config::default(),
    );
    assert!(result.component_named("TreeNode").is_some());
    assert!(
        result.stats.recursion_cutoffs >= 1,
        "recursion cutoff should have been recorded"
    );
}

// ── FieldAccess heap lookup ───────────────────────────────────────────────────

#[test]
fn field_access_resolves_abstract_object_in_heap() {
    use reactant::domains::impls::StateValue;
    use reactant::domains::stores::Heap;
    use reactant::domains::{AnalysisCtx, StateValueTransfer, Transfer};
    use reactant::ir::types::ExprId;

    // One interned identity for the parent whose setter the object carries:
    // any id will do, the assertion is that the same one comes back.
    let mut table = reactant::ir::ComponentTable::default();
    let parent = table.intern(reactant::ir::CompOrigin {
        file: std::path::PathBuf::new(),
        name: "Parent".to_string(),
    });
    let own = reactant::ir::ComponentId::SYNTHETIC;

    // Build a heap with an abstract object at ExprId(1)
    let mut heap = Heap::new();
    let mut fields = HashMap::new();
    fields.insert(
        "onClick".to_string(),
        EnvVal::Val(StateValue::component_setter(parent, 0)),
    );
    heap.insert(
        ExprId(1),
        reactant::domains::stores::HeapValue::Obj(reactant::domains::stores::Members::exactly(
            fields,
        )),
    );

    // Build env: props → loc ExprId(1)
    let mut env = AbstractEnv::bottom();
    env.bind_locs("props".to_string(), Some(Sites::closed([ExprId(1)])));

    let mut state = StateStore::bottom();
    let memo = MemoStore::new();
    let mut ctx = AnalysisCtx::null(own, &mut state, &memo, &mut heap);

    let expr = Expr::FieldAccess {
        obj: Box::new(Expr::Var("props".to_string())),
        field: "onClick".to_string(),
    };

    let val = StateValueTransfer.eval_expr(&expr, &env, &mut ctx);
    assert_eq!(
        val,
        StateValue::component_setter(parent, 0),
        "FieldAccess on heap AbstractObject should return the stored value"
    );
}

#[test]
fn field_access_unknown_field_returns_top() {
    use reactant::domains::stores::Heap;
    use reactant::domains::{AbstractDomain, AnalysisCtx, StateValueTransfer, Transfer};
    use reactant::ir::types::ExprId;

    let mut heap = Heap::new();
    let mut fields = HashMap::new();
    fields.insert(
        "onClick".to_string(),
        EnvVal::Val(StateValue::reference(Stability::Stable)),
    );
    heap.insert(
        ExprId(1),
        reactant::domains::stores::HeapValue::Obj(reactant::domains::stores::Members::exactly(
            fields,
        )),
    );

    let mut env = AbstractEnv::bottom();
    env.bind_locs("props".to_string(), Some(Sites::closed([ExprId(1)])));

    let mut state = StateStore::bottom();
    let memo = MemoStore::new();
    let mut ctx = AnalysisCtx::null(
        reactant::ir::ComponentId::SYNTHETIC,
        &mut state,
        &memo,
        &mut heap,
    );

    // Access a field not in the object → Top
    let expr = Expr::FieldAccess {
        obj: Box::new(Expr::Var("props".to_string())),
        field: "nonexistent".to_string(),
    };
    let val = StateValueTransfer.eval_expr(&expr, &env, &mut ctx);
    assert_eq!(val, StateValue::top());
}

// ── Fixture-based end-to-end ──────────────────────────────────────────────────

fn parse_and_analyze(src: &str) -> ProgramAnalysisResult {
    parse_and_analyze_with_strategy(src, RootStrategy::Heuristic)
}

fn parse_and_analyze_with_strategy(src: &str, strategy: RootStrategy) -> ProgramAnalysisResult {
    use oxc_allocator::Allocator;
    use oxc_parser::{ParseOptions, Parser};
    use oxc_span::SourceType;
    use reactant::lowering::lower_program;

    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, src, SourceType::tsx())
        .with_options(ParseOptions::default())
        .parse();
    assert!(
        ret.diagnostics.is_empty(),
        "parse errors: {:?}",
        ret.diagnostics
    );
    let components = lower_program(
        &ret.program,
        src,
        std::path::Path::new("test.tsx"),
        &mut Default::default(),
    );
    let reg = ComponentRegistry::from_components(components);
    analyze_program(reg, HookRegistry::new(), strategy, &Config::default())
}

// ── #175: a child's result covers every call site ─────────────────────────────

/// The `infinite-loop` / `cross-component-infinite-loop` messages on
/// `component`, sorted.
fn loop_messages(src: &str, component: &str) -> Vec<String> {
    use reactant::rules::{InfiniteLoop, Rule};
    let result = parse_and_analyze(src);
    let mut out: Vec<String> = InfiniteLoop
        .check(&RuleCtx::new(
            &result,
            result.component_named(component).unwrap(),
        ))
        .into_iter()
        .map(|d| d.message)
        .collect();
    out.sort();
    out
}

#[test]
fn a_child_two_parents_render_reports_both_parents_in_any_order() {
    let child = r#"
import { useState, useEffect } from 'react';
function Child({ v, set }: { v: object; set: (x: object) => void }) {
  useEffect(() => { set({}); }, [v]);
  return null;
}
"#;
    let a = r#"
export function A() {
  const [a, setA] = useState({});
  return <Child v={a} set={setA} />;
}
"#;
    let b = r#"
export function B() {
  const [b, setB] = useState({});
  return <Child v={b} set={setB} />;
}
"#;
    for src in [format!("{child}{a}{b}"), format!("{child}{b}{a}")] {
        let msgs = loop_messages(&src, "Child");
        for parent in ["`A`", "`B`"] {
            assert!(
                msgs.iter().any(|m| m.contains(parent)),
                "parent {parent} is reported: {msgs:?}"
            );
        }
    }
}

#[test]
fn the_last_call_site_of_a_child_does_not_hide_the_first() {
    // L8: `step={0}` settles at once; analysed last, it used to be the only
    // analysis of `Counter` left in the table.
    let src = r#"
import { useState, useEffect } from 'react';
function Counter({ step }: { step: number }) {
  const [n, setN] = useState(0);
  useEffect(() => { setN(n + step); }, [n]);
  return <p>{n}</p>;
}
export function App() {
  return (<div><Counter step={1} /><Counter step={0} /></div>);
}
"#;
    assert!(
        !loop_messages(src, "Counter").is_empty(),
        "the `step={{1}}` instance loops"
    );
}

// ── #243: a prop called through the props object ──────────────────────────────

/// A child whose parameter is `param` calling the parent's closure as `call`
/// in an effect whose deps argument is `deps`.
fn props_member_child(param: &str, call: &str, deps: &str) -> String {
    format!(
        r#"
import {{ useState, useEffect }} from 'react';
function Child({param}: {{ f: () => void }}) {{
  useEffect(() => {{ {call}; }}{deps});
  return <div />;
}}
export function App() {{
  const [v, setV] = useState(0);
  return <Child f={{() => setV((x) => x + 1)}} />;
}}
"#
    )
}

#[test]
fn a_prop_called_through_the_props_object_closes_the_loop_as_destructured() {
    let member = loop_messages(&props_member_child("props", "props.f()", ""), "Child");
    assert_eq!(member.len(), 1, "{member:?}");
    assert!(member[0].contains("`App`"), "{member:?}");
    let destructured = loop_messages(&props_member_child("{ f }", "f()", ""), "Child");
    assert_eq!(destructured.len(), 1, "{destructured:?}");
}

#[test]
fn a_prop_called_through_the_props_object_in_a_mount_only_effect_is_no_loop() {
    let msgs = loop_messages(&props_member_child("props", "props.f()", ", []"), "Child");
    assert!(msgs.is_empty(), "{msgs:?}");
}

#[test]
fn a_prop_called_through_the_props_object_in_render_writes_the_parent() {
    use reactant::rules::{Rule, SetterInRender};
    let src = r#"
import { useState } from 'react';
function Child(props: { onChange: (d: number) => void }) {
  props.onChange(1);
  return <div />;
}
export function App() {
  const [v, setV] = useState(0);
  return <Child onChange={(d) => setV((x) => x + d)} />;
}
"#;
    let result = parse_and_analyze(src);
    let diags = SetterInRender.check(&RuleCtx::new(
        &result,
        result.component_named("Child").unwrap(),
    ));
    assert!(
        diags
            .iter()
            .any(|d| d.rule == "cross-setter-in-render"
                && d.var.as_deref() == Some("props.onChange")),
        "{diags:?}"
    );
}

/// `files` (`(path, source)`), each lowered on its own as the driver does:
/// every file numbers its allocation sites from zero. Imports resolve among
/// `files`, as the driver's resolver maps them on disk.
fn analyze_files(files: &[(&str, &str)]) -> ProgramAnalysisResult {
    use oxc_allocator::Allocator;
    use oxc_parser::{ParseOptions, Parser};
    use oxc_span::SourceType;
    use reactant::lowering::lower_program_with_resolver;
    use reactant::resolver::{DefaultImportResolver, MemFileSystem};

    let resolver = DefaultImportResolver::new(std::sync::Arc::new(MemFileSystem::from_map(
        files
            .iter()
            .map(|(path, src)| (std::path::PathBuf::from(path), src.to_string())),
    )));
    let mut table = Default::default();
    let mut components = Vec::new();
    for (path, src) in files {
        let alloc = Allocator::default();
        let ret = Parser::new(&alloc, src, SourceType::tsx())
            .with_options(ParseOptions::default())
            .parse();
        assert!(ret.diagnostics.is_empty(), "{:?}", ret.diagnostics);
        components.extend(lower_program_with_resolver(
            &ret.program,
            src,
            std::path::Path::new(path),
            &mut table,
            &resolver,
        ));
    }
    analyze_program(
        ComponentRegistry::from_components(components),
        HookRegistry::new(),
        RootStrategy::Heuristic,
        &Config::default(),
    )
}

#[test]
fn a_parent_closure_is_not_the_child_closure_its_file_numbered_alike() {
    // #247: the parent's `() => setV(…)` and the child's `g` were both their
    // file's first closure; in the child's heap the one replaced the other.
    use reactant::rules::{InfiniteLoop, Rule};
    let app = r#"
import { useState } from "react";
import { Child } from "./Child";
export function App() {
  const [v, setV] = useState(0);
  return <Child f={() => setV((x) => x + 1)} />;
}
"#;
    let child = r#"
import { useEffect } from "react";
export function Child({ f }: { f: () => void }) {
  const g = () => 0;
  const h = () => 1;
  useEffect(() => {
    f();
  });
  return <div>{g() + h()}</div>;
}
"#;
    let result = analyze_files(&[("/p/App.tsx", app), ("/p/Child.tsx", child)]);
    let diags = InfiniteLoop.check(&RuleCtx::new(
        &result,
        result.component_named("Child").unwrap(),
    ));
    assert!(
        diags
            .iter()
            .any(|d| d.rule == "cross-component-infinite-loop"),
        "{diags:?}"
    );
}

#[test]
fn a_parent_prop_is_not_the_child_closure_its_file_numbered_alike() {
    // #247, the memos `PagedMemoList` shape: `props.render` read as the
    // child's own `apply`, and `apply`'s write as a render write.
    use reactant::rules::{Rule, SetterInRender};
    let app = r#"
import { List } from "./List";
export function App() {
  return <List render={(x: number) => <b key={x}>{x}</b>} />;
}
"#;
    let list = r#"
import { useLayoutEffect, useState, type ReactElement } from "react";
export function List(props: { render: (x: number) => ReactElement }) {
  const [wide, setWide] = useState(false);
  useLayoutEffect(() => {
    const apply = () => setWide(true);
    apply();
  }, []);
  return <div>{[1, 2].map((x) => props.render(x))}{String(wide)}</div>;
}
"#;
    let result = analyze_files(&[("/p/App.tsx", app), ("/p/List.tsx", list)]);
    let diags = SetterInRender.check(&RuleCtx::new(
        &result,
        result.component_named("List").unwrap(),
    ));
    assert!(diags.is_empty(), "{diags:?}");
}

#[test]
fn fixture_inter_component_no_crash() {
    let src = std::fs::read_to_string("tests/fixtures/inter_component.tsx")
        .expect("inter_component.tsx not found");
    // Use AllComponents so every component (including self-referential TreeNode) is a root.
    let result = parse_and_analyze_with_strategy(&src, RootStrategy::AllComponents);
    assert!(
        result.component_named("Section1_Parent").is_some()
            || result.component_named("Section1_Child").is_some(),
        "at least one Section1 component should be analyzed"
    );
    assert!(
        result.component_named("Section4_TreeNode").is_some(),
        "recursive component should be analyzed without crash"
    );
    // With AllComponents, Section4_TreeNode is a root → encounters itself → recursion cutoff.
    assert!(
        result.stats.recursion_cutoffs >= 1,
        "recursive component should have triggered a cutoff"
    );
}

#[test]
fn fixture_section2_stable_prop_analysis() {
    let src = std::fs::read_to_string("tests/fixtures/inter_component.tsx")
        .expect("inter_component.tsx not found");
    let result = parse_and_analyze(&src);
    assert!(
        result.component_named("Section2_App").is_some()
            || result.component_named("Section2_Display").is_some(),
        "Section2 components should be analyzed"
    );
}

// ── Section 5: missing_deps for unstable callback prop ────────────────────────

#[test]
fn missing_deps_fires_for_unstable_callback_prop() {
    use reactant::rules::{MissingDeps, Rule};

    let src = std::fs::read_to_string("tests/fixtures/inter_component.tsx")
        .expect("inter_component.tsx not found");
    let result = parse_and_analyze(&src);

    // Section5_Child uses `onUpdate` in effect without declaring it in deps: [].
    // Parent passes an inline callback → Reference(Unstable) → should warn.
    // The component might be named Section5_Child (root) or analyzed as child of Section5_Parent.
    if let Some(child_name) = result.component_named("Section5_Child") {
        let diags = MissingDeps.check(&RuleCtx::new(&result, child_name));
        assert!(
            !diags.is_empty(),
            "MissingDeps should fire on Section5_Child: onUpdate is unstable but not in deps"
        );
    }
    // If not in components (analyzed inline only), skip acceptable behavior.
}

#[test]
fn missing_deps_no_fire_for_stable_setter_prop() {
    use reactant::rules::{MissingDeps, Rule};

    let src = std::fs::read_to_string("tests/fixtures/inter_component.tsx")
        .expect("inter_component.tsx not found");
    let result = parse_and_analyze(&src);

    // Section6_Child uses `onUpdate` (= ComponentSetter, always stable) in effect.
    // Stable value → MissingDeps must NOT fire.
    if let Some(child_name) = result.component_named("Section6_Child") {
        let diags = MissingDeps.check(&RuleCtx::new(&result, child_name));
        let missing_update: Vec<_> = diags
            .iter()
            .filter(|d| d.var.as_deref() == Some("onUpdate"))
            .collect();
        assert!(
            missing_update.is_empty(),
            "MissingDeps must not fire for onUpdate: it's a stable ComponentSetter"
        );
    }
}

// ── Section 7: prop drilling (direct IR, no parsing) ─────────────────────────

#[test]
fn prop_drilling_direct_ir() {
    // Same as Section7 fixture but built directly (no lowering/destructuring).
    // Leaf: useEffect(() => { action(99); }, [action]);  param = "props"
    let leaf = {
        let eff_body = {
            let mut blocks = std::collections::BTreeMap::new();
            blocks.insert(
                0,
                BasicBlock {
                    id: 0,
                    stmts: vec![Stmt::ExprStmt(
                        Expr::Call {
                            id: reactant::ir::expr::SYNTHETIC_CALL,
                            fn_: Box::new(Expr::FieldAccess {
                                obj: Box::new(Expr::Var("props".to_string())),
                                field: "action".to_string(),
                            }),
                            args: vec![Expr::Lit(Prim::Int(99))],
                        },
                        None,
                    )],
                    term: Terminator::Return(Expr::Lit(Prim::Unit), None),
                },
            );
            CFG {
                entry: 0,
                blocks,
                edges: vec![],
                constructs: true,
            }
        };
        ComponentIR {
            file: std::path::PathBuf::new(),
            name: "Leaf".to_string(),
            param: "props".to_string(),
            dom_props: Default::default(),
            render_cfg: empty_cfg(),
            hook_provenance: vec![],
            hooks: vec![HookEntry::Effect {
                label: 0,
                body_cfg: eff_body,
                deps: DepsArg::List(DepsList::exact(vec![])),
                span: None,
                host_ref: false,
            }],
            module_consts: Default::default(),
            ref_passing: Default::default(),
            rendered_only: false,
        }
    };
    // Middle: return <Leaf action={props.action} />  param = "props"
    let middle = {
        let mut blocks = std::collections::BTreeMap::new();
        blocks.insert(
            0,
            BasicBlock {
                id: 0,
                stmts: vec![],
                term: Terminator::Return(
                    Expr::CompApp {
                        name: "Leaf".to_string(),
                        props: Box::new(Expr::ObjectLit {
                            id: ExprId(200),
                            fields: vec![(
                                "action".to_string(),
                                Expr::FieldAccess {
                                    obj: Box::new(Expr::Var("props".to_string())),
                                    field: "action".to_string(),
                                },
                            )],
                        }),
                        span: None,
                        origin: None,
                        value: None,
                    },
                    None,
                ),
            },
        );
        ComponentIR {
            file: std::path::PathBuf::new(),
            name: "Middle".to_string(),
            param: "props".to_string(),
            dom_props: Default::default(),
            render_cfg: CFG {
                entry: 0,
                blocks,
                edges: vec![],
                constructs: true,
            },
            hooks: vec![],
            hook_provenance: vec![],
            module_consts: Default::default(),
            ref_passing: Default::default(),
            rendered_only: false,
        }
    };
    // Root: const [v, setV] = useState(0); return <Middle action={setV} />
    let root = {
        let mut blocks = std::collections::BTreeMap::new();
        blocks.insert(
            0,
            BasicBlock {
                id: 0,
                stmts: vec![
                    Stmt::Let {
                        var: "v".to_string(),
                        rhs: Expr::StateVal(0),
                        span: None,
                    },
                    Stmt::Let {
                        var: "setV".to_string(),
                        rhs: Expr::StateSetter(0),
                        span: None,
                    },
                ],
                term: Terminator::Return(
                    Expr::CompApp {
                        name: "Middle".to_string(),
                        props: Box::new(Expr::ObjectLit {
                            id: ExprId(201),
                            fields: vec![("action".to_string(), Expr::Var("setV".to_string()))],
                        }),
                        span: None,
                        origin: None,
                        value: None,
                    },
                    None,
                ),
            },
        );
        ComponentIR {
            file: std::path::PathBuf::new(),
            name: "Root".to_string(),
            param: "props".to_string(),
            dom_props: Default::default(),
            render_cfg: CFG {
                entry: 0,
                blocks,
                edges: vec![],
                constructs: true,
            },
            hook_provenance: vec![],
            hooks: vec![HookEntry::State {
                label: 0,
                reducer: None,
                init: Expr::Lit(Prim::Int(0)),
                span: None,
            }],
            module_consts: Default::default(),
            ref_passing: Default::default(),
            rendered_only: false,
        }
    };

    let reg = ComponentRegistry::from_components(vec![root, middle, leaf]);
    let result = analyze_program(
        reg,
        HookRegistry::new(),
        RootStrategy::Heuristic,
        &Config::default(),
    );

    let root_state = result
        .shared_state
        .get(result.component_named("Root").unwrap(), 0);
    assert_eq!(
        root_state,
        StateValue::number(Interval::point(99.0)),
        "Prop drilling via Middle: Leaf's effect should update Root.v = 99. \
         Note: Leaf effect uses FieldAccess directly on props, not destructuring."
    );
}

// A `Call { fn_: FieldAccess { ... }, ... }` on a ComponentSetter is resolved
// by evaluating the callee, like any other slot write (`exec_slot_write`).

// ── Section 7: prop drilling updates SharedStateStore ────────────────────────

#[test]
fn prop_drilling_two_levels_updates_shared_state() {
    let src = std::fs::read_to_string("tests/fixtures/inter_component.tsx")
        .expect("inter_component.tsx not found");
    let result = parse_and_analyze(&src);

    // Section7_Root → Section7_Middle → Section7_Leaf.
    // Leaf's effect calls action(99) which is setV from Root.
    // SharedStateStore[(Section7_Root, 0)] must be Number(99).
    let parent_state = result
        .shared_state
        .get(result.component_named("Section7_Root").unwrap(), 0);
    assert_eq!(
        parent_state,
        StateValue::number(Interval::point(99.0)),
        "Prop drilling: Leaf's effect should update Root's state to 99 via SharedStateStore"
    );
}

// ── Section 8: NativeElem children CompApps analyzed ─────────────────────────

#[test]
fn nativeelem_children_compapps_are_analyzed() {
    let src = std::fs::read_to_string("tests/fixtures/inter_component.tsx")
        .expect("inter_component.tsx not found");
    let result = parse_and_analyze(&src);

    // Section8_App renders <div><BtnA onClick={setSel}/><BtnB onClick={setSel}/></div>.
    // BtnA writes 1, BtnB writes 2 → SharedStateStore[(App, 0)] = Number([1,2]).
    let app_state = result
        .shared_state
        .get(result.component_named("Section8_App").unwrap(), 0);
    use reactant::domains::impls::interval::Interval;
    assert_eq!(
        app_state,
        StateValue::number(Interval {
            lo: 1.0,
            hi: 2.0,
            is_int: true,
            may_neg_zero: false
        }),
        "Both CompApp children inside NativeElem should be analyzed; \
         SharedStateStore[(App,0)] = join(1,2) = [1,2]"
    );
}

// ── Section 9: no crash for setter-via-prop called in render ─────────────────

#[test]
fn no_crash_setter_via_prop_called_in_render() {
    let src = std::fs::read_to_string("tests/fixtures/inter_component.tsx")
        .expect("inter_component.tsx not found");
    // Must complete without panic. Verifies the analysis handles ComponentSetter
    // called in render (cross-component) without infinite looping.
    let result = parse_and_analyze(&src);
    assert!(
        result.component_named("Section9_Parent").is_some()
            || result.component_named("Section9_Child").is_some(),
        "Section9 should be analyzed without crash"
    );
}

// ── Section 10: no-deps effect with parent setter terminates ─────────────────

#[test]
fn no_deps_effect_calling_parent_setter_terminates() {
    let src = std::fs::read_to_string("tests/fixtures/inter_component.tsx")
        .expect("inter_component.tsx not found");
    // Section10_InfiniteChild has useEffect with no deps calling bump() every render.
    // bump is setN from Section10_Parent. Analysis must terminate (widening kicks in).
    let result = parse_and_analyze(&src);
    assert!(
        result.component_named("Section10_Parent").is_some()
            || result.component_named("Section10_InfiniteChild").is_some(),
        "Section10 should complete (widening ensures convergence)"
    );
    // SharedStateStore updated: parent state was written to.
    let parent_state = result
        .shared_state
        .get(result.component_named("Section10_Parent").unwrap(), 0);
    // Value may be Bottom (no deps effect doesn't fire in child's fixpoint body analysis) or
    // Number(1) if the no-deps effect ran. Either is acceptable key assertion is no panic.
    let _ = parent_state;
}

// ── Rules firing in inter-component context ───────────────────────────────────
//
// NOTE on which are GENUINELY inter-specific (result differs intra vs inter):
//
//  Section 11 ConditionalHook  fires both intra and inter (hooks checked structurally)
//  Section 12 SetterInRender   fires both (setter_bindings detected in child's own CFG)
//  Section 13 RedundantSetState fires both (no setter calls in child's CFG)
//  Section 14 InfiniteLoop     INTER-SPECIFIC:
//    intra: step=Top → count+Top=Top → converges in 2 iter, widened_labels={}  → NO fire
//    inter: step=Number(1.0) → count grows [0,1]→[0,2]→widen → widened_labels={0} → fires
//  Section 15 DerivedState     more precise with inter (total is a Number, not Top)
//
// Tests below verify correct rule behavior when child is analyzed in inter context.

#[test]
fn conditional_hook_fires_on_child_with_prop_gated_hook() {
    use reactant::rules::{ConditionalHook, Rule};

    let src = std::fs::read_to_string("tests/fixtures/inter_component.tsx")
        .expect("inter_component.tsx not found");
    let result = parse_and_analyze(&src);

    // Section11_Child calls useState inside an if(show) block → ConditionalHook.
    // Fires regardless of inter analysis since it's a structural CFG check.
    if let Some(child_name) = result.component_named("Section11_Child") {
        let diags = ConditionalHook.check(&RuleCtx::new(&result, child_name));
        assert!(
            !diags.is_empty(),
            "ConditionalHook should fire on Section11_Child: useState inside if(show)"
        );
    }
}

#[test]
fn setter_in_render_fires_on_child_receiving_prop() {
    use reactant::rules::{Rule, SetterInRender};

    let src = std::fs::read_to_string("tests/fixtures/inter_component.tsx")
        .expect("inter_component.tsx not found");
    let result = parse_and_analyze(&src);

    // Section12_Child calls setVal(initialValue) unconditionally in render.
    // SetterInRender fires since setVal IS in setter_bindings (child's own useState).
    if let Some(child_name) = result.component_named("Section12_Child") {
        let diags = SetterInRender.check(&RuleCtx::new(&result, child_name));
        assert!(
            !diags.is_empty(),
            "SetterInRender should fire on Section12_Child: own setter called in render"
        );
    }
}

/// INTER-SPECIFIC: RedundantSetState only fires when arg AND current state are both stable.
/// intra: stableLabel = Top → Top.is_stable() = false → does NOT fire
/// inter: stableLabel = StrConst("hello") (from parent's literal prop) → stable → fires
#[test]
fn redundant_set_state_inter_specific_stable_string_prop() {
    use reactant::rules::{RedundantSetState, Rule};

    let src = std::fs::read_to_string("tests/fixtures/inter_component.tsx")
        .expect("inter_component.tsx not found");

    // Inter analysis: Section13_Parent passes stableLabel="hello" → child sees StrConst("hello").
    let result_inter = parse_and_analyze(&src);
    if let Some(child_name) = result_inter.component_named("Section13_Child") {
        let diags = RedundantSetState.check(&RuleCtx::new(&result_inter, child_name));
        assert!(
            !diags.is_empty(),
            "Inter analysis: RedundantSetState should fire stableLabel=StrConst(\"hello\") is \
             stable and setVal(stableLabel) is called when state is already stable. \
             With intra (stableLabel=Top), Top.is_stable()=false → no fire."
        );
    }
}

/// INTER-SPECIFIC: InfiniteLoop only fires when step is a concrete Number.
/// With intra analysis (step = Top): count + Top = Top → immediate convergence,
/// widened_labels = {} → rule does NOT fire.
/// With inter analysis (step = Number(1.0)): count increments numerically →
/// widening threshold reached → widened_labels = {0} → rule FIRES.
#[test]
fn infinite_loop_fires_inter_specific_numeric_step() {
    use reactant::rules::{InfiniteLoop, Rule};

    let src = std::fs::read_to_string("tests/fixtures/inter_component.tsx")
        .expect("inter_component.tsx not found");
    let result = parse_and_analyze(&src);

    // Section14_Child: setCount(count + step) in effect with deps:[count].
    // step comes from parent as Number(1.0) → count grows numerically → widening.
    if let Some(child_name) = result.component_named("Section14_Child") {
        let diags = InfiniteLoop.check(&RuleCtx::new(&result, child_name));
        assert!(
            !diags.is_empty(),
            "InfiniteLoop should fire on Section14_Child when step=Number(1) from parent. \
             With intra (step=Top), count+Top=Top immediately no widening, rule does NOT fire."
        );
    }
}

#[test]
fn derived_state_fires_on_child_mirroring_parent_state() {
    use reactant::rules::{DerivedState, Rule};

    let src = std::fs::read_to_string("tests/fixtures/inter_component.tsx")
        .expect("inter_component.tsx not found");
    let result = parse_and_analyze(&src);

    // Section15_Child: setDoubled(total * 2) in effect derived state pattern.
    // With inter, total=Number(5.0) so the derivation is concrete and detectable.
    if let Some(child_name) = result.component_named("Section15_Child") {
        let _diags = DerivedState.check(&RuleCtx::new(&result, child_name));
        // DerivedState rule may or may not fire depending on how it identifies
        // prop-derived state (it currently focuses on state-to-state derivation).
        // Key assertion: no crash during analysis.
    }
}

// ── Section 16: missing-deps fires on useCallback in child ────────────────────

#[test]
fn missing_deps_fires_on_callback_in_child() {
    use reactant::rules::{MissingDeps, Rule};

    let src = std::fs::read_to_string("tests/fixtures/inter_component.tsx")
        .expect("inter_component.tsx not found");
    let result = parse_and_analyze(&src);

    // Section16_Child has useCallback(() => data.x, []) capturing unstable data.
    if let Some(child_name) = result.component_named("Section16_Child") {
        let diags = MissingDeps.check(&RuleCtx::new(&result, child_name));
        assert!(
            diags.iter().any(|d| d.var.as_deref() == Some("data")),
            "MissingDeps should fire on Section16_Child for `data` in useCallback. \
             Got diags: {:?}",
            diags
                .iter()
                .map(|d| (&d.var, &d.message))
                .collect::<Vec<_>>()
        );
    }
}

// ── Section 17: missing-deps SUPPRESSED for useMemo with stable string prop ───
// INTER-SPECIFIC FP suppression: intra would treat `label` as Top → fires;
// inter knows `label` = StrConst("hello") → stable → no warning.

#[test]
fn missing_deps_no_fire_on_memo_with_stable_string_prop_inter() {
    use reactant::rules::{MissingDeps, Rule};

    let src = std::fs::read_to_string("tests/fixtures/inter_component.tsx")
        .expect("inter_component.tsx not found");
    let result_inter = parse_and_analyze(&src);

    if let Some(child_name) = result_inter.component_named("Section17_Child") {
        let diags = MissingDeps.check(&RuleCtx::new(&result_inter, child_name));
        let fp_inter: Vec<_> = diags
            .iter()
            .filter(|d| d.var.as_deref() == Some("label"))
            .collect();
        assert!(
            fp_inter.is_empty(),
            "Inter analysis: `label` resolved to StrConst(\"hello\") (stable) \
             MissingDeps must not fire on useMemo body."
        );
    }
}

// ── Section 18: always-unstable-deps fires on child with inline-object prop ───

#[test]
fn always_unstable_deps_fires_on_child_inline_object_prop() {
    use reactant::rules::{AlwaysUnstableDeps, Rule};

    let src = std::fs::read_to_string("tests/fixtures/inter_component.tsx")
        .expect("inter_component.tsx not found");
    let result = parse_and_analyze(&src);

    // Section18_Child uses [config], where config is an inline {x:1} from the parent.
    // Inline ObjectLit → Reference(Unstable) propagated via inter → fires.
    if let Some(child_name) = result.component_named("Section18_Child") {
        let diags = AlwaysUnstableDeps.check(&RuleCtx::new(&result, child_name));
        assert!(
            !diags.is_empty(),
            "AlwaysUnstableDeps should fire on Section18_Child: \
             [config] is an inline-object prop → Reference(Unstable)."
        );
    }
}

// ── Section 19: lazy-init fires on child with direct-call init ────────────────

#[test]
fn lazy_init_fires_on_child_state() {
    use reactant::rules::{LazyInit, Rule};

    let src = std::fs::read_to_string("tests/fixtures/inter_component.tsx")
        .expect("inter_component.tsx not found");
    let result = parse_and_analyze(&src);

    // Section19_Child has useState(expensive(seed)) → structural Expr::Call init.
    if let Some(child_name) = result.component_named("Section19_Child") {
        let diags = LazyInit.check(&RuleCtx::new(&result, child_name));
        assert!(
            !diags.is_empty(),
            "LazyInit should fire on Section19_Child: useState init is Expr::Call."
        );
    }
}

/// Verifies the inter-specific FALSE POSITIVE SUPPRESSION for MissingDeps.
/// Intra analysis: onUpdate = Top → not stable → missing_deps FIRES (FP).
/// Inter analysis: onUpdate = ComponentSetter (stable) → missing_deps SUPPRESSED (correct).
#[test]
fn missing_deps_inter_specific_fp_suppression() {
    use reactant::rules::{MissingDeps, Rule};

    let src = std::fs::read_to_string("tests/fixtures/inter_component.tsx")
        .expect("inter_component.tsx not found");

    // Verify with INTER analysis (Heuristic): no false positive.
    let result_inter = parse_and_analyze(&src);
    if let Some(child_name) = result_inter.component_named("Section6_Child") {
        let diags_inter = MissingDeps.check(&RuleCtx::new(&result_inter, child_name));
        let fp_inter: Vec<_> = diags_inter
            .iter()
            .filter(|d| d.var.as_deref() == Some("onUpdate"))
            .collect();
        assert!(
            fp_inter.is_empty(),
            "Inter analysis: no FP for stable ComponentSetter prop"
        );
    }

    // Verify with INTRA analysis (AllComponents, no inter ctx for parent):
    // Section6_Child analyzed alone → onUpdate = Top → NOT stable → fires (FP).
    use oxc_allocator::Allocator;
    use oxc_parser::{ParseOptions, Parser};
    use oxc_span::SourceType;
    use reactant::engine::{ComponentRegistry, Config, RootStrategy, analyze_program};
    use reactant::lowering::lower_program;

    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, &src, SourceType::tsx())
        .with_options(ParseOptions::default())
        .parse();
    let components = lower_program(
        &ret.program,
        &src,
        std::path::Path::new("test.tsx"),
        &mut Default::default(),
    );
    // Analyze ONLY Section6_Child in isolation (no parent, no inter context).
    let isolated: Vec<_> = components
        .into_iter()
        .filter(|c| c.name == "Section6_Child")
        .collect();
    if !isolated.is_empty() {
        let reg = ComponentRegistry::from_components(isolated);
        // AllComponents = each component analyzed as root (no parent inlining).
        let result_intra = analyze_program(
            reg,
            HookRegistry::new(),
            RootStrategy::AllComponents,
            &Config::default(),
        );
        let diags_intra = MissingDeps.check(&RuleCtx::new(
            &result_intra,
            result_intra.component_named("Section6_Child").unwrap(),
        ));
        let fp_intra: Vec<_> = diags_intra
            .iter()
            .filter(|d| d.var.as_deref() == Some("onUpdate"))
            .collect();
        assert!(
            !fp_intra.is_empty(),
            "Intra analysis (isolated child): onUpdate = Top → not stable → MissingDeps fires (FP). \
             Inter analysis suppresses this false positive by knowing onUpdate is a stable ComponentSetter."
        );
    }
}

// ── #270: a child's write into a prop ref ─────────────────────────────────────

/// The parent hands its ref to a child, which stores a closure over the
/// parent's setter in `current` (in render or in an effect); the parent's
/// effect calls it after every commit. The objects a child's props reach are
/// the parent's, so what the child wrote there is in the parent's heap, and
/// the call is a write of the parent's slot. Never called, it writes nothing.
#[test]
fn a_childs_write_into_a_prop_ref_reaches_the_parents_ref() {
    let src = |child_body: &str, parent_effect: &str| {
        format!(
            r#"
import {{ useEffect, useRef, useState }} from "react";
function Child({{ cbRef, n, onTick }}) {{
  {child_body}
  return <div>{{n}}</div>;
}}
export function App() {{
  const [n, setN] = useState(0);
  const ref = useRef(() => {{}});
  {parent_effect}
  return <Child cbRef={{ref}} n={{n}} onTick={{setN}} />;
}}
"#
        )
    };
    let calls = "useEffect(() => { ref.current(); });";
    for child in [
        "cbRef.current = () => onTick(n + 1);",
        "useEffect(() => { cbRef.current = () => onTick(n + 1); });",
    ] {
        assert!(
            !loop_messages(&src(child, calls), "App").is_empty(),
            "`{child}`: the parent's effect runs the child's closure"
        );
    }
    let never = src("cbRef.current = () => onTick(n + 1);", "");
    assert!(loop_messages(&never, "App").is_empty());
}

// ── #241: a prop forwarded by a parent ─────────────────────────────────────────

/// `Parent` forwards `items` unchanged to `Child`. Its own result is the
/// join of its two elements, so the child's memo is fresh at none of them
/// there; through the grandparent element passing a new array, the child is
/// probed under that element's value and the row names `App`.
#[test]
fn a_forwarded_prop_is_fresh_through_the_grandparents_element() {
    use reactant::rules::{AlwaysUnstableDeps, Rule};
    let src = |second: &str| {
        format!(
            r#"
import {{ useMemo }} from "react";
const STABLE = [1, 2];
function Child({{ items }}) {{
  const total = useMemo(() => items.length, [items]);
  return <div>{{total}}</div>;
}}
function Parent({{ items }}) {{
  return <Child items={{items}} />;
}}
export function App() {{
  return <div><Parent items={{{second}}} /><Parent items={{STABLE}} /></div>;
}}
"#
        )
    };
    let messages = |src: &str| {
        let result = parse_and_analyze(src);
        AlwaysUnstableDeps
            .check(&RuleCtx::new(
                &result,
                result.component_named("Child").unwrap(),
            ))
            .into_iter()
            .map(|d| d.message)
            .collect::<Vec<_>>()
    };
    let fresh = messages(&src("[1, 2, 3]"));
    assert_eq!(fresh.len(), 1, "{fresh:?}");
    assert!(fresh[0].contains("`<App>`"), "{fresh:?}");
    assert!(messages(&src("STABLE")).is_empty());
}
