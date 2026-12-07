//! #471: a state slot points where the values stored into it do — its
//! initial value, a lazy initializer's result, every write's argument, a
//! reducer's return — so a call through what a read of the slot hands back
//! runs the closure it holds, where it is called.
use reactant::domains::StateValue;
use reactant::engine::{
    AnalysisResult, ComponentRegistry, Config, HookRegistry, ProgramAnalysisResult, RootStrategy,
    WriterPhase, WriterRegion, analyze_program,
};
use reactant::rules::{Rule, RuleCtx, SetterInRender, Severity};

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
    analyze_program(
        ComponentRegistry::from_components(components),
        HookRegistry::new(),
        RootStrategy::Heuristic,
        &Config::default(),
    )
}

fn comp<'a>(r: &'a ProgramAnalysisResult, name: &str) -> &'a AnalysisResult<StateValue> {
    &r.components[&r.component_named(name).unwrap()]
}

fn setter_in_render(r: &ProgramAnalysisResult, name: &str) -> Vec<Severity> {
    let id = r.component_named(name).unwrap();
    SetterInRender
        .check(&RuleCtx::new(r, id))
        .into_iter()
        .map(|d| d.severity())
        .collect()
}

/// Does the writer relation hold a write through `setN` the render runs?
fn render_write(c: &AnalysisResult<StateValue>) -> bool {
    c.slot_writers.iter().any(|w| {
        w.region == WriterRegion::Render
            && w.phase == WriterPhase::Render
            && reactant::ir::source_name(&w.setter) == "setN"
    })
}

const SRC: &str = r#"
import { useEffect, useReducer, useState } from "react";

export function Initial() {
  const [n, setN] = useState(0);
  const [s] = useState({ tick: () => setN(n + 1) });
  s.tick();
  return <p>{n}</p>;
}

export function Lazy() {
  const [n, setN] = useState(0);
  const [tick] = useState(() => () => setN(n + 1));
  tick();
  return <p>{n}</p>;
}

export function Written() {
  const [n, setN] = useState(0);
  const [s, setS] = useState({ tick() {} });
  useEffect(() => {
    setS({ tick: () => setN(n + 1) });
  }, []);
  s.tick();
  return <p>{n}</p>;
}

export function Reduced() {
  const [n, setN] = useState(0);
  const [s, dispatch] = useReducer((_, a) => a, { tick() {} });
  useEffect(() => {
    dispatch({ tick: () => setN(n + 1) });
  }, []);
  s.tick();
  return <p>{n}</p>;
}

export function OnClick() {
  const [n, setN] = useState(0);
  const [s] = useState({ tick: () => setN(n + 1) });
  return <button onClick={() => s.tick()}>{n}</button>;
}

export function StableApi() {
  const [open, setOpen] = useState(false);
  const [api] = useState(() => ({ open: () => setOpen(true) }));
  return <button onClick={api.open}>{String(open)}</button>;
}
"#;

#[test]
fn a_call_through_a_slot_runs_what_was_stored_into_it() {
    let r = parse_and_analyze(SRC);
    for name in ["Initial", "Lazy", "Written", "Reduced"] {
        assert!(
            render_write(comp(&r, name)),
            "{name}: the render calls the closure the slot holds: {:?}",
            comp(&r, name).slot_writers
        );
        assert_eq!(
            setter_in_render(&r, name),
            vec![Severity::Warning],
            "{name}"
        );
    }
}

#[test]
fn a_closure_the_slot_holds_run_from_a_click_writes_nothing_in_render() {
    let r = parse_and_analyze(SRC);
    for name in ["OnClick", "StableApi"] {
        assert!(!render_write(comp(&r, name)), "{name}");
        assert!(setter_in_render(&r, name).is_empty(), "{name}");
    }
}
