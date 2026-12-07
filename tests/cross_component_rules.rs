/// Integration tests for cross-component rules:
/// - `cross-setter-in-render`  (SetterInRender)
/// - `cross-component-infinite-loop`  (InfiniteLoop)
///
/// All tests parse tests/fixtures/inter_component.tsx and run `analyze_program`
/// with the Heuristic root strategy so children are analysed top-down (inter),
/// giving their block_states ComponentSetter values from parent props.
use reactant::rules::RuleCtx;
use reactant::{
    engine::{
        ComponentRegistry, Config, HookRegistry, ProgramAnalysisResult, RootStrategy,
        analyze_program,
    },
    rules::{InfiniteLoop, Rule, SetterInRender, Severity},
};

// ── helpers ───────────────────────────────────────────────────────────────────

fn parse_and_analyze(src: &str) -> ProgramAnalysisResult {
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
    analyze_program(
        reg,
        HookRegistry::new(),
        RootStrategy::Heuristic,
        &Config::default(),
    )
}

fn fixture() -> String {
    std::fs::read_to_string("tests/fixtures/inter_component.tsx")
        .expect("inter_component.tsx not found")
}

// ── cross-setter-in-render ────────────────────────────────────────────────────

/// Section 9: reset(0) called unconditionally in render. The parent's slot
/// may already hold 0, and React drops an update that stores what the slot
/// holds: a Warning, never an Error (#447).
#[test]
fn cross_setter_in_render_fires_unconditional() {
    let result = parse_and_analyze(&fixture());
    let Some(child) = result.component_named("Section9_Child") else {
        return;
    };
    let diags = SetterInRender.check(&RuleCtx::new(&result, child));
    assert!(
        !diags.is_empty(),
        "cross-setter-in-render should fire on Section9_Child"
    );
    assert_eq!(
        diags[0].severity(),
        Severity::Warning,
        "a value the parent's slot may hold proves no re-render"
    );
    assert!(
        diags[0].message.contains("reset"),
        "diagnostic should name the setter variable"
    );
}

/// Section 9: parent component should NOT produce cross-setter-in-render.
#[test]
fn cross_setter_in_render_no_fire_on_parent() {
    let result = parse_and_analyze(&fixture());
    let Some(parent) = result.component_named("Section9_Parent") else {
        return;
    };
    let diags = SetterInRender.check(&RuleCtx::new(&result, parent));
    assert!(
        diags.is_empty(),
        "cross-setter-in-render must not fire on Section9_Parent (it owns the setter)"
    );
}

/// Section 20: setter only wrapped in onClick callback, never called directly in render.
/// cross-setter-in-render must NOT fire.
#[test]
fn cross_setter_in_render_no_fire_setter_in_callback() {
    let result = parse_and_analyze(&fixture());
    let Some(child) = result.component_named("Section20_SafeChild") else {
        return;
    };
    let diags = SetterInRender.check(&RuleCtx::new(&result, child));
    assert!(
        diags.is_empty(),
        "setter only used inside onClick callback prop must not fire"
    );
}

/// Section 21: reset(0) called on a conditional path → Warning (not Error).
#[test]
fn cross_setter_in_render_conditional_is_warning() {
    let result = parse_and_analyze(&fixture());
    let Some(child) = result.component_named("Section21_Child") else {
        return;
    };
    let diags = SetterInRender.check(&RuleCtx::new(&result, child));
    assert!(
        !diags.is_empty(),
        "cross-setter-in-render should fire on Section21_Child (conditional path)"
    );
    assert_eq!(
        diags[0].severity(),
        Severity::Warning,
        "conditional call: call block does not dominate all exits → Warning"
    );
}

// ── cross-component-infinite-loop ─────────────────────────────────────────────

/// Section 10: `bump(1)` writes a CONSTANT parent state converges [0,1], bounded.
/// React bails out when state doesn't change → NOT an infinite loop → must NOT fire.
#[test]
fn cross_component_infinite_loop_no_fire_constant_write() {
    let result = parse_and_analyze(&fixture());
    let Some(child) = result.component_named("Section10_InfiniteChild") else {
        return;
    };
    let diags = InfiniteLoop.check(&RuleCtx::new(&result, child));
    let cross: Vec<_> = diags
        .iter()
        .filter(|d| d.rule == "cross-component-infinite-loop")
        .collect();
    assert!(
        cross.is_empty(),
        "bump(1) writes constant → bounded write → not a proven infinite loop"
    );
}

/// Section 28: `bump(n+1)` unbounded increment, no deps.
/// SharedStateStore grows without bound → proven loop → must fire.
#[test]
fn cross_component_infinite_loop_fires_unbounded_nodeps() {
    let result = parse_and_analyze(&fixture());
    let Some(child) = result.component_named("Section28_Child") else {
        return;
    };
    let diags = InfiniteLoop.check(&RuleCtx::new(&result, child));
    let cross: Vec<_> = diags
        .iter()
        .filter(|d| d.rule == "cross-component-infinite-loop")
        .collect();
    assert!(
        !cross.is_empty(),
        "bump(n+1) causes unbounded SharedStateStore growth → infinite loop"
    );
    assert!(cross[0].message.contains("bump"));
    assert!(
        cross[0].message.contains("parent"),
        "message should point to the parent component: {}",
        cross[0].message
    );
}

/// Section 22: effect with deps: [] (mount-only) → must NOT fire.
#[test]
fn cross_component_infinite_loop_no_fire_mount_only() {
    let result = parse_and_analyze(&fixture());
    let Some(child) = result.component_named("Section22_Child") else {
        return;
    };
    let diags = InfiniteLoop.check(&RuleCtx::new(&result, child));
    assert!(
        diags.is_empty(),
        "mount-only effect (deps: []) cannot cause a render loop must not fire"
    );
}

/// Section 23: effect with `[value]` where `value = Number([0,+inf])` (widens) →
/// no dep provably stable → equivalent to no-deps → cross-component-infinite-loop fires.
/// The diagnostic message mentions that the deps do not gate the effect.
#[test]
fn cross_component_infinite_loop_fires_all_unstable_deps() {
    let result = parse_and_analyze(&fixture());
    let Some(child) = result.component_named("Section23_Child") else {
        return;
    };
    let diags = InfiniteLoop.check(&RuleCtx::new(&result, child));
    assert!(
        !diags.is_empty(),
        "cross-component-infinite-loop should fire: [value] is entirely unstable \
         (Number widens) → effect runs every render → infinite loop"
    );
    // The row states what the arm established: the dep not proven stable,
    // and the condition a loop needs, not a re-fire it did not prove.
    assert!(
        diags[0]
            .message
            .contains("Its deps are not proven stable (`value`")
            && diags[0]
                .message
                .contains("if a re-render of `Section23_Parent` changes one of them")
            && !diags[0].message.contains("effect fires again"),
        "{}",
        diags[0].message
    );
}

// ── indirect calls via local wrappers ────────────────────────────────────────

/// Section 24: local wrapper `doReset()` calls own setter setter-in-render fires Error.
#[test]
fn setter_in_render_via_local_wrapper_is_error() {
    use reactant::rules::{Rule, SetterInRender};
    let result = parse_and_analyze(&fixture());
    let Some(comp) = result.component_named("Section24_Counter") else {
        return;
    };
    let diags = SetterInRender.check(&RuleCtx::new(&result, comp));
    assert!(
        !diags.is_empty(),
        "setter-in-render should fire: doReset() calls setCount unconditionally"
    );
    assert_eq!(
        diags[0].severity(),
        Severity::Error,
        "unconditional B6 call propagates outer block_id → Error"
    );
}

/// Section 25: child wraps ComponentSetter prop in local fn, calls it in render
/// (block_id propagated through B6). `reset(0)` may store what the parent's
/// slot holds: a Warning (#447).
#[test]
fn cross_setter_in_render_via_wrapper_is_found() {
    let result = parse_and_analyze(&fixture());
    let Some(child) = result.component_named("Section25_Child") else {
        return;
    };
    let diags = SetterInRender.check(&RuleCtx::new(&result, child));
    assert!(
        !diags.is_empty(),
        "cross-setter-in-render should fire: handleReset() wraps ComponentSetter prop"
    );
    assert_eq!(diags[0].severity(), Severity::Warning);
}

/// A parent's setter called on every render of the child with a new
/// reference re-renders the parent at every render: the certified Error.
/// The same write of a primitive is a Warning (#447).
#[test]
fn cross_setter_in_render_is_an_error_only_for_a_new_reference() {
    let src = |arg: &str| {
        format!(
            r#"
import {{ useState }} from "react";
const Child = ({{ reset }}: {{ reset: (v: unknown) => void }}) => {{
  reset({arg});
  return <span />;
}};
export function App() {{
  const [o, setO] = useState<unknown>(0);
  return <><Child reset={{setO}} />{{String(o)}}</>;
}}
"#
        )
    };
    let severities = |arg: &str| {
        let result = parse_and_analyze(&src(arg));
        let child = result.component_named("Child").unwrap();
        SetterInRender
            .check(&RuleCtx::new(&result, child))
            .iter()
            .map(|d| d.severity())
            .collect::<Vec<_>>()
    };
    assert_eq!(severities("{}"), [Severity::Error]);
    assert_eq!(severities("0"), [Severity::Warning]);
}

/// Section 26: two-level wrapper (outer → inner → setter). depth=2 required.
#[test]
fn setter_in_render_two_level_wrapper_fires() {
    use reactant::rules::{Rule, SetterInRender};
    let result = parse_and_analyze(&fixture());
    let Some(comp) = result.component_named("Section26_Counter") else {
        return;
    };
    let diags = SetterInRender.check(&RuleCtx::new(&result, comp));
    assert!(
        !diags.is_empty(),
        "setter-in-render should fire at depth=2: outer() → inner() → setN()"
    );
}

/// Section 27: wrapper only called from onClick, never in render no fire.
#[test]
fn setter_in_render_no_fire_wrapper_in_handler() {
    use reactant::rules::{Rule, SetterInRender};
    let result = parse_and_analyze(&fixture());
    let Some(comp) = result.component_named("Section27_Safe") else {
        return;
    };
    let diags = SetterInRender.check(&RuleCtx::new(&result, comp));
    assert!(
        diags.is_empty(),
        "wrapper only in onClick handler must not fire in render"
    );
}

// ── sanity: no rule fires on clean components ─────────────────────────────────

/// Section 2 (clean display component with a stable prop) → neither rule fires.
#[test]
fn neither_rule_fires_on_clean_component() {
    let result = parse_and_analyze(&fixture());
    for name in ["Section2_Display", "Section2_App"] {
        let Some(key) = result.component_named(name) else {
            continue;
        };
        assert!(
            SetterInRender.check(&RuleCtx::new(&result, key)).is_empty(),
            "cross-setter-in-render must not fire on {name}"
        );
        assert!(
            InfiniteLoop.check(&RuleCtx::new(&result, key)).is_empty(),
            "cross-component-infinite-loop must not fire on {name}"
        );
    }
}

// ── analysis-limit Info diagnostics ──────────────────────────────────────────

use reactant::rules::AnalysisLimitInfo;

/// An unknown component (not in registry) referenced from a parent emits Info.
#[test]
fn unknown_component_emits_info() {
    // Parent references `Unknown` which is not in the source → not in registry.
    let src = r#"
        import React, { useState } from 'react';
        function Parent() {
            const [n, setN] = useState(0);
            return <Unknown value={n} />;
        }
    "#;
    let result = parse_and_analyze(src);
    let diags = AnalysisLimitInfo.check(&RuleCtx::new(
        &result,
        result.component_named("Parent").unwrap(),
    ));
    assert!(
        diags.iter().any(|d| d.message.contains("Unknown")),
        "should emit Info for missing component `Unknown`, got: {:?}",
        diags
    );
    assert!(
        diags.iter().all(|d| d.severity() == Severity::Info),
        "all analysis-limit diags must be Info"
    );
}

/// A recursive component reference emits Info on the parent that first inlines it.
///
/// `Heuristic` root detection: `Tree` appears as a callee so it is NOT a root.
/// `App` is the root → top-down analysis inlines `Tree`, which then references
/// itself → recursion guard fires → Info recorded on `Tree` (the caller at that point).
#[test]
fn recursive_component_emits_info() {
    let src = r#"
        import React, { useState } from 'react';
        function App() {
            return <Tree depth={5} />;
        }
        function Tree({ depth }) {
            const [open, setOpen] = useState(false);
            return <Tree depth={depth - 1} />;
        }
    "#;
    let result = parse_and_analyze(src);
    // The recursion fires while analyzing Tree (it calls itself).
    // Stats record (caller="Tree", callee="Tree").
    let diags = AnalysisLimitInfo.check(&RuleCtx::new(
        &result,
        result.component_named("Tree").unwrap(),
    ));
    assert!(
        diags.iter().any(|d| d.message.contains("Tree")),
        "should emit Info for recursive cutoff of `Tree`, got: {:?}",
        diags
    );
    assert!(
        diags.iter().all(|d| d.severity() == Severity::Info),
        "all analysis-limit diags must be Info"
    );
}

// ── #119 — the owner is read at the call site, not somewhere in the body ─────

fn child_rules(src: &str) -> Vec<String> {
    let result = parse_and_analyze(src);
    let child = result.component_named("Child").expect("Child not analyzed");
    SetterInRender
        .check(&RuleCtx::new(&result, child))
        .into_iter()
        .map(|d| d.rule.to_string())
        .collect()
}

/// The existential over block envs said "somewhere in this body `f` held the
/// parent's setter", and every call of `f` inherited that — including calls
/// after `f` was reassigned to a plain function. That reached **Error**.
#[test]
fn a_reassigned_prop_is_not_a_cross_component_write() {
    let r = child_rules(
        r#"
        import { useState } from "react";
        function Child({ onUpdate, cond }) {
          let f = () => {};
          if (cond) { f = onUpdate; }
          f = () => {};
          f();
          return <div/>;
        }
        export function Parent() {
          const [n, setN] = useState(0);
          return <Child onUpdate={setN} cond={true} />;
        }
        "#,
    );
    assert!(
        !r.iter().any(|x| x == "cross-setter-in-render"),
        "`f` is a plain arrow at the call: {r:?}"
    );
}

/// The other side, and the reason the abstract env cannot answer this: at the
/// call block the env holds the *join* of the arrow and the setter, and that
/// join drops setter-ness. Refuting on the env would delete this true finding.
#[test]
fn a_conditionally_assigned_prop_still_fires() {
    let r = child_rules(
        r#"
        import { useState } from "react";
        function Child({ onUpdate, cond }) {
          let f = () => {};
          if (cond) { f = onUpdate; }
          f();
          return <div/>;
        }
        export function Parent() {
          const [n, setN] = useState(0);
          return <Child onUpdate={setN} cond={true} />;
        }
        "#,
    );
    assert!(
        r.iter().any(|x| x == "cross-setter-in-render"),
        "on the `cond` path this really does write the parent's slot: {r:?}"
    );
}

// ── #483 — the parent's re-render must be able to move a dep ─────────────────

/// The loop rows of `Child`: each row's hook and message.
fn child_loop_rows(src: &str) -> Vec<(Option<reactant::ir::HookLabel>, String)> {
    let result = parse_and_analyze(src);
    let child = result.component_named("Child").expect("Child not analyzed");
    InfiniteLoop
        .check(&RuleCtx::new(&result, child))
        .into_iter()
        .map(|d| (d.hook_label, d.message))
        .collect()
}

const OWN_STATE_DEP: &str = r#"
    import { useEffect, useState } from "react";
    function Child({ onAdd }) {
      const [t, setT] = useState(0);
      useEffect(() => { onAdd((n) => n + 1); }, [t]);
      return <button onClick={() => setT(t + 1)}>+</button>;
    }
    export function App() {
      const [n, setN] = useState(0);
      return <div>{n}<Child onAdd={setN} /></div>;
    }
"#;

/// The only dep is the child's own state, which the parent's re-render does
/// not move: the effect runs once, whatever it writes into the parent.
#[test]
fn a_dep_no_parent_render_moves_closes_no_cross_loop() {
    let rows = child_loop_rows(OWN_STATE_DEP);
    assert!(rows.is_empty(), "no dep moves with `App`: {rows:?}");
}

/// The other side: the dep is the parent's state, handed down.
#[test]
fn a_dep_on_the_parent_state_keeps_the_cross_loop() {
    let rows = child_loop_rows(
        r#"
        import { useEffect, useState } from "react";
        function Child({ n, onSet }) {
          useEffect(() => { onSet(n + 1); }, [n]);
          return null;
        }
        export function App() {
          const [n, setN] = useState(0);
          return <Child n={n} onSet={setN} />;
        }
        "#,
    );
    assert!(
        rows.iter()
            .any(|(_, m)| m.contains("state setter of parent `App`")),
        "{rows:?}"
    );
}

/// A child's own slot its render writes from a prop moves with the parent.
#[test]
fn a_dep_written_at_render_keeps_the_cross_loop() {
    let rows = child_loop_rows(
        r#"
        import { useEffect, useState } from "react";
        function Child({ n, onAdd }) {
          const [m, setM] = useState(n);
          if (m !== n) setM(n);
          useEffect(() => { onAdd((v) => v + 1); }, [m]);
          return null;
        }
        export function App() {
          const [n, setN] = useState(0);
          return <Child n={n} onAdd={setN} />;
        }
        "#,
    );
    assert!(
        rows.iter()
            .any(|(_, m)| m.contains("state setter of parent `App`")),
        "{rows:?}"
    );
}

/// A child's own slot another effect copies from the parent's state: the
/// loop runs through both effects, and the churn graph's cycle claims it on
/// each once the arm leaves the second one.
#[test]
fn a_dep_another_effect_moves_is_claimed_by_the_cycle() {
    let rows = child_loop_rows(
        r#"
        import { useEffect, useState } from "react";
        function Child({ n, onAdd }) {
          const [m, setM] = useState(-1);
          useEffect(() => { setM(n); }, [n]);
          useEffect(() => { onAdd((v) => v + 1); }, [m]);
          return null;
        }
        export function App() {
          const [n, setN] = useState(0);
          return <Child n={n} onAdd={setN} />;
        }
        "#,
    );
    let effects: std::collections::HashSet<_> = rows.iter().map(|(l, _)| *l).collect();
    assert_eq!(effects.len(), 2, "{rows:?}");
}

/// A reassignment whose right-hand side *mentions* a setter refutes nothing.
#[test]
fn a_reassignment_that_still_reaches_the_setter_fires() {
    let r = child_rules(
        r#"
        import { useState } from "react";
        function Child({ onUpdate, cond }) {
          let f = () => {};
          if (cond) { f = onUpdate; }
          f = () => { onUpdate(1); };
          f();
          return <div/>;
        }
        export function Parent() {
          const [n, setN] = useState(0);
          return <Child onUpdate={setN} cond={true} />;
        }
        "#,
    );
    assert!(
        r.iter().any(|x| x == "cross-setter-in-render"),
        "the new body calls the setter: {r:?}"
    );
}
