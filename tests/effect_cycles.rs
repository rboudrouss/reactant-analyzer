//! Integration tests for F5b — multi-effect churn cycles (`churn_graph`).
//!
//! A loop spread across several effects (A deps `[a]` freshly sets `b`;
//! B deps `[b]` freshly sets `a`) is invisible to the fixpoint arm
//! (references converge under join) and to the self-churn arm (no effect
//! both reads and writes the same slot). The churn graph proves these, plus
//! the degenerate no-deps self-loop and the cross-component single-effect
//! loop that `Versioned`-dep gating used to silence.

use reactant::rules::RuleCtx;
use reactant::{
    engine::{
        ComponentRegistry, Config, HookRegistry, ProgramAnalysisResult, RootStrategy,
        analyze_program,
    },
    rules::{InfiniteLoop, Rule, Severity},
};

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
    let path = std::path::Path::new("test.tsx");
    let components = lower_program(&ret.program, src, path, &mut Default::default());
    let hooks =
        reactant::lowering::lower_custom_hooks(&ret.program, src, path, &mut Default::default());
    let reg = ComponentRegistry::from_components(components);
    analyze_program(
        reg,
        HookRegistry::from_hooks(hooks),
        RootStrategy::Heuristic,
        &Config::default(),
    )
}

fn infinite_loop_diags(src: &str, component: &str) -> Vec<(String, Severity, String)> {
    let result = parse_and_analyze(src);
    InfiniteLoop
        .check(&RuleCtx::new(
            &result,
            result.component_named(component).unwrap(),
        ))
        .into_iter()
        .map(|d| (d.rule.to_string(), d.severity(), d.message))
        .collect()
}

// ── indirect callbacks ───────────────────────────────────────────────────────

#[test]
fn effect_with_a_variable_callback_is_still_analysed() {
    // The inline form has always been reported. Passing the identical body by
    // name used to hand the engine an `Unreachable` CFG, so the component came
    // out clean *and* certified `verified infinite-loop`.
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [c, setC] = useState(0);
  const handler = () => { setC(c + 1); };
  useEffect(handler);
  return <div>{c}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        !diags.is_empty(),
        "an effect whose callback is passed by name must still be analysed"
    );
}

// ── all-must cycles → Error ──────────────────────────────────────────────────

#[test]
fn two_effect_object_cycle_is_error() {
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [a, setA] = useState({ n: 0 });
  const [b, setB] = useState({ n: 0 });
  useEffect(() => { setB({ from: a.n }); }, [a]);
  useEffect(() => { setA({ from: b.n }); }, [b]);
  return <div>{a.n + b.n}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    let errors: Vec<_> = diags
        .iter()
        .filter(|(r, s, _)| r == "infinite-loop" && *s == Severity::Error)
        .collect();
    assert_eq!(errors.len(), 2, "one Error per cycle effect: {diags:?}");
    assert!(
        errors[0].2.contains("state-update cycle"),
        "message should describe the cycle: {}",
        errors[0].2
    );
    assert!(
        errors[0].2.contains("`a`") && errors[0].2.contains("`b`"),
        "cycle path should name both slots: {}",
        errors[0].2
    );
}

#[test]
fn three_effect_cycle_is_error() {
    // a → b → c → a: exercises SCC + path reconstruction beyond a 2-cycle.
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [a, setA] = useState({ n: 0 });
  const [b, setB] = useState({ n: 0 });
  const [c, setC] = useState({ n: 0 });
  useEffect(() => { setB({ from: a.n }); }, [a]);
  useEffect(() => { setC({ from: b.n }); }, [b]);
  useEffect(() => { setA({ from: c.n }); }, [c]);
  return <div/>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    let errors = diags
        .iter()
        .filter(|(r, s, _)| r == "infinite-loop" && *s == Severity::Error)
        .count();
    assert_eq!(errors, 3, "one Error per cycle effect: {diags:?}");
}

#[test]
fn nodeps_fresh_object_write_is_error() {
    // No dependency array: the effect re-runs after every render, and every
    // run stores a fresh reference — a length-1 cycle needing no partner.
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [o, setO] = useState({ n: 0 });
  useEffect(() => { setO({ n: 1 }); });
  return <div>{o.n}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags.iter().any(|(r, s, m)| r == "infinite-loop"
            && *s == Severity::Error
            && m.contains("no dependency array")),
        "no-deps fresh write must be an Error: {diags:?}"
    );
}

// ── may cycles → Warning ─────────────────────────────────────────────────────

#[test]
fn nodeps_conditional_fresh_write_is_worded_as_possible() {
    // The self-edge is a may (the write sits behind `flag`): a Warning, and
    // the message must not assert the loop the severity does not claim.
    let src = r#"
import { useState, useEffect } from 'react';
export function C({ flag }) {
  const [o, setO] = useState({});
  useEffect(() => { if (flag) setO({ a: 1 }); });
  return <div>{o.a}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    let (_, sev, msg) = diags
        .iter()
        .find(|(r, _, m)| r == "infinite-loop" && m.contains("no dependency array"))
        .unwrap_or_else(|| panic!("expected the no-deps self-loop: {diags:?}"));
    assert_eq!(*sev, Severity::Warning);
    assert!(msg.contains("possible infinite render loop"), "{msg}");
}

#[test]
fn multi_writer_revival_is_warning() {
    // e1's guarded write to `b` would converge alone, but e3 also writes `b`
    // (reviving the guard on the next automatic round) → the convergence
    // kill must NOT apply → the a→b→a cycle is real → Warning (conditional
    // write, so no must proof). e3's own edge `a → b` lies on the cycle too:
    // it reports one (#263).
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [a, setA] = useState(null);
  const [b, setB] = useState(null);
  useEffect(() => { if (!b) setB({ src: 'e1' }); }, [a]);
  useEffect(() => { setA({ src: 'e2' }); }, [b]);
  useEffect(() => { setB(null); }, [a]);
  return <div/>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    let warnings = diags
        .iter()
        .filter(|(r, s, m)| {
            r == "infinite-loop" && *s == Severity::Warning && m.contains("state-update cycle")
        })
        .count();
    assert_eq!(warnings, 3, "may-cycle → Warning per effect: {diags:?}");
}

#[test]
fn cross_component_object_churn_warns() {
    // Child effect deps on a prop versioned by the parent slot and freshly
    // rewrites that slot through a ComponentSetter prop. The Versioned dep
    // gates the old cross arm (correctly — coupled with this one); the churn
    // graph closes the (Parent, data) self-loop. Warning ceiling: cross
    // must-rerun is unprovable.
    let src = r#"
import { useState, useEffect } from 'react';
export function Parent() {
  const [data, setData] = useState({ n: 0 });
  return <Child value={data} onUpdate={setData} />;
}
function Child({ value, onUpdate }) {
  useEffect(() => { onUpdate({ n: value.n, seen: true }); }, [value]);
  return <div/>;
}
"#;
    let result = parse_and_analyze(src);
    let Some(child) = result.component_named("Child") else {
        return;
    };
    let diags = InfiniteLoop.check(&RuleCtx::new(&result, child));
    let cross: Vec<_> = diags
        .iter()
        .filter(|d| d.rule == "cross-component-infinite-loop")
        .collect();
    assert_eq!(cross.len(), 1, "cross churn loop must warn: {diags:?}");
    assert_eq!(cross[0].severity(), Severity::Warning, "Warning ceiling");
    assert!(
        cross[0].message.contains("`Parent`"),
        "message should name the parent: {}",
        cross[0].message
    );
}

#[test]
fn a_closure_reads_a_variable_assigned_after_it_was_created() {
    // #215: a closure captures `x`, not its value `0` at creation. The
    // effect calls it after `x = 1`, so it writes `n + 1`, every render.
    let src = r#"
import { useState, useEffect } from 'react';
export function App() {
  const [n, setN] = useState(0);
  let x = 0;
  const bump = () => setN(n + x);
  x = 1;
  useEffect(() => { bump(); });
  return <div>{n}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "App");
    assert!(
        diags
            .iter()
            .any(|(r, s, _)| r == "infinite-loop" && *s != Severity::Info),
        "{diags:?}"
    );
}

#[test]
fn a_closure_prop_over_a_moving_slot_is_rerun_at_each_value() {
    // Every render passes `() => setN(n + 1)`: the same reference, but a
    // closure over a new `n`. The child cache keyed on the props' values
    // alone answered the first `n`'s analysis for every later one, so the
    // write never grew past `1` and the loop was missed.
    let src = r#"
import { useState, useEffect } from 'react';
function Child({ tick }) {
  useEffect(() => { tick(); });
  return null;
}
export function App() {
  const [n, setN] = useState(0);
  const cb = () => setN(n + 1);
  return <Child tick={cb} />;
}
"#;
    let diags = infinite_loop_diags(src, "Child");
    assert!(
        diags
            .iter()
            .any(|(r, _, m)| r == "cross-component-infinite-loop" && m.contains("`tick`")),
        "{diags:?}"
    );
}

#[test]
fn a_callback_inside_an_object_prop_is_run_by_the_child() {
    // #216: `api.tick()` resolves through the object literal the parent
    // passed, two heap levels deep, and its write into the parent's slot is
    // a row of the child's effect.
    let src = r#"
import { useState, useEffect } from 'react';
function Child({ api }) {
  useEffect(() => { api.h.tick(); });
  return null;
}
export function App() {
  const [n, setN] = useState(0);
  const cb = () => setN(n + 1);
  return <Child api={{ h: { tick: cb } }} />;
}
"#;
    let diags = infinite_loop_diags(src, "Child");
    assert!(
        diags
            .iter()
            .any(|(r, _, m)| r == "cross-component-infinite-loop" && m.contains("`api.h.tick`")),
        "{diags:?}"
    );
}

// ── convergent / acyclic patterns → silent ───────────────────────────────────

#[test]
fn guarded_fetch_once_pair_is_silent() {
    // Both writes are guarded and each slot has a single effect writer: once
    // written, the guards are dead — the pair converges after one round.
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [a, setA] = useState(null);
  const [b, setB] = useState(null);
  useEffect(() => { if (!b) setB({ src: 'e1' }); }, [a]);
  useEffect(() => { if (!a) setA({ src: 'e2' }); }, [b]);
  return <div>{a && b ? 'ok' : 'loading'}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags.is_empty(),
        "guarded fetch-once pair converges: {diags:?}"
    );
}

#[test]
fn stable_write_breaks_cycle() {
    // setB(CONST) stores the same reference every time: `b` changes once
    // (init → CONST) then never again — no a→b edge, no cycle. The Info
    // marker on the b→a edge (write outside deps, deps imprecision) stays.
    let src = r#"
import { useState, useEffect } from 'react';
const CONST_B = { fixed: true };
export function C() {
  const [a, setA] = useState({ n: 0 });
  const [b, setB] = useState({ n: 0 });
  useEffect(() => { setB(CONST_B); }, [a]);
  useEffect(() => { setA({ from: b }); }, [b]);
  return <div/>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        !diags
            .iter()
            .any(|(r, s, _)| r == "infinite-loop" && *s != Severity::Info),
        "a stable write breaks the cycle: {diags:?}"
    );
}

#[test]
fn derived_chain_dag_is_silent() {
    // a → b → c is a DAG, not a cycle: the common derived-state chain must
    // stay clean (Info markers for writes outside deps are allowed).
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [a, setA] = useState({ n: 0 });
  const [b, setB] = useState({ n: 0 });
  const [c, setC] = useState({ n: 0 });
  useEffect(() => { setB({ from: a.n }); }, [a]);
  useEffect(() => { setC({ from: b.n }); }, [b]);
  return <div/>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        !diags
            .iter()
            .any(|(r, s, _)| r == "infinite-loop" && *s != Severity::Info),
        "derived chains are acyclic: {diags:?}"
    );
}

#[test]
fn mount_only_effects_never_cycle() {
    // deps: [] fires once — even a mutually-fresh pair cannot loop.
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [a, setA] = useState({ n: 0 });
  const [b, setB] = useState({ n: 0 });
  useEffect(() => { setB({ from: a.n }); }, []);
  useEffect(() => { setA({ from: b.n }); }, []);
  return <div/>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(diags.is_empty(), "mount-only effects: {diags:?}");
}

#[test]
fn numeric_cycle_not_double_reported() {
    // A numeric cycle is the churn graph's: no step is proven to settle, so
    // each of its effects reports it once, as the cycle (#265: the widening
    // arm reported each effect instead, and the graph stood aside).
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [x, setX] = useState(0);
  const [y, setY] = useState(0);
  useEffect(() => { setY(x + 1); }, [x]);
  useEffect(() => { setX(y + 1); }, [y]);
  return <div>{x + y}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    let loops: Vec<_> = diags
        .iter()
        .filter(|(r, _, _)| r == "infinite-loop")
        .collect();
    assert_eq!(loops.len(), 2, "one diag per effect: {diags:?}");
    assert!(
        loops
            .iter()
            .all(|(_, _, m)| m.contains("state-update cycle")),
        "each effect reports the cycle: {diags:?}"
    );
}

// ── ADR-021 §5 regression: a ⊤ dep must not gate an effect ────────────────────
//
// The gate (`all_deps_provably_stable`) now stands in front of the
// cross-component arm only: #265 retired the widening arm these tests used to
// read, whose claim on a self-write under a prop dep the child's own
// re-render cannot make (it keeps its props; the oracle converges in 2
// renders). A write of the parent's slot through a setter prop is the arm the
// gate still decides.

/// The gated effect: it pushes the parent's slot through its setter prop,
/// under `deps`.
fn cross_write_under(deps: &str) -> String {
    format!(
        r#"
import {{ useState, useEffect }} from 'react';
function C({{ data, setX }}: {{ data: unknown; setX: (f: (x: number) => number) => void }}) {{
  const label = "fixed";
  useEffect(() => {{
    setX((x) => x + 1);
  }}, [{deps}]);
  return null;
}}
export function P({{ data }}: {{ data: unknown }}) {{
  const [x, setX] = useState(0);
  return <div>{{x}}<C data={{data}} setX={{setX}} /></div>;
}}
"#
    )
}

fn cross_arm_fires(deps: &str) -> bool {
    infinite_loop_diags(&cross_write_under(deps), "C")
        .iter()
        .any(|(rule, _, m)| {
            rule == "cross-component-infinite-loop" && m.contains("a state setter of parent")
        })
}

#[test]
fn top_prop_dep_does_not_silence_self_write_loop() {
    // `data` is a prop → ⊤ (Unknown). The retired gate keyed on `is_unstable`
    // (PerRender-only), so a ⊤ dep read as "not changing", the effect was
    // skipped, and the write was never reported — the shipped false negative.
    // `may_change` (⊤ → true) no longer un-gates it. Reverting the gate to
    // `is_unstable` fails this test.
    assert!(
        cross_arm_fires("data"),
        "{:?}",
        infinite_loop_diags(&cross_write_under("data"), "C")
    );
    // Control: a provably stable dep alone gates the effect.
    assert!(!cross_arm_fires("label"));
}

#[test]
fn stable_dep_alongside_top_dep_does_not_gate_self_write_loop() {
    // Quantifier sibling of the ⊤ FN above: React re-runs an effect when ANY
    // dep changed (OR semantics), so one provably-stable dep (`label`) among
    // moving ones gates nothing — `data` (⊤) can still re-trigger the effect.
    // The first cut of the gate (`all_deps_may_change`) skipped as soon as ONE
    // dep was provably stable, resurrecting the FN one stable dep away. The
    // sound gate skips only when EVERY dep is provably stable. Reverting
    // `all_deps_provably_stable` to the any-stable quantifier fails this test.
    assert!(cross_arm_fires("label, data"));
}

/// `...rest` is a new object at every render, so an effect on `[rest]` re-runs
/// after each one, while `rest.x` still reads the prop it copies (#295: the
/// rest was bound to the props object itself, held across the loop).
#[test]
fn a_rest_prop_is_a_new_object_at_every_render() {
    let src = r#"
import { useState, useEffect } from 'react';
export function Whole({ a, ...rest }) {
  const [s, setS] = useState({});
  useEffect(() => { setS({}); }, [rest]);
  return <div>{a}</div>;
}
export function Member({ a, ...rest }) {
  const [s, setS] = useState({});
  useEffect(() => { setS({}); }, [rest.x]);
  return <div>{a}</div>;
}
"#;
    let whole = infinite_loop_diags(src, "Whole");
    assert!(
        whole.iter().any(|(rule, _, _)| rule == "infinite-loop"),
        "an effect on `[rest]` re-runs at every render: {whole:?}"
    );
    let member = infinite_loop_diags(src, "Member");
    assert!(
        member.is_empty(),
        "`rest.x` is the prop, held across the loop: {member:?}"
    );
}

#[test]
fn all_stable_deps_gate_self_write_effect() {
    // Complement guard: when EVERY dep is provably stable the effect re-runs
    // at most once after mount — it cannot loop, and the gate must kill the
    // check (this is what keeps the ∀-stable quantifier from over-firing).
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const label = "fixed";
  const other = 42;
  const [n, setN] = useState(0);
  useEffect(() => {
    setN(n + 1);
  }, [label, other]);
  return <div>{n}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags.iter().all(|(rule, _, _)| rule != "infinite-loop"),
        "all-stable deps gate the effect: no infinite-loop expected, got: {diags:?}"
    );
}

// ── #26: auto-run continuations in a no-deps effect ─────────────────────────

#[test]
fn a_deferred_fresh_write_in_a_no_deps_effect_is_a_self_sustaining_loop() {
    // The effect re-runs after every render; the `.then` continuation runs
    // after every run and stores a fresh reference, which is a render. The
    // rules-layer collector classified the nested write as "never
    // self-sustaining"; the writer row's phase says `Deferred`, which is
    // exactly as self-sustaining as the body (ADR-042 §4).
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [data, setData] = useState({});
  useEffect(() => {
    fetch("/api").then(() => setData({ loaded: true }));
  });
  return <div>{String(data.loaded)}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags
            .iter()
            .any(|(rule, sev, _)| rule == "infinite-loop" && *sev == Severity::Warning),
        "a deferred fresh write in a no-deps effect must be reported: {diags:?}"
    );
    assert!(
        diags.iter().all(|(_, sev, _)| *sev != Severity::Error),
        "a deferred write is never on all paths of the body: {diags:?}"
    );
}

#[test]
fn a_listener_write_in_a_no_deps_effect_needs_an_event_and_is_not_a_loop() {
    // The other nested shape: a write only a registered listener reaches
    // fires once per user event, so the loop is not self-sustaining. The
    // row's phase is `Handler` and the graph builds no edge from it.
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [pos, setPos] = useState({ x: 0 });
  useEffect(() => {
    const h = (e) => setPos({ x: e.clientX });
    window.addEventListener("mousemove", h);
    return () => window.removeEventListener("mousemove", h);
  });
  return <div>{pos.x}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags.iter().all(|(rule, _, _)| rule != "infinite-loop"),
        "a listener write needs a user event per iteration: {diags:?}"
    );
}

// ── #156: a fresh spelling settles nothing ───────────────────────────────────

#[test]
fn a_guard_compared_against_a_fresh_allocation_holds_again_after_the_write() {
    // `x` is a new object on every run, so `s !== x` is true after every
    // write: a real loop. The relational arm used to read `s !== x` and
    // `setS(x)` as two spellings of one value and kill the edge.
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [s, setS] = useState(null);
  useEffect(() => {
    const x = {};
    if (s !== x) setS(x);
  }, [s]);
  return <div>{s ? 'y' : 'n'}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags
            .iter()
            .any(|(rule, sev, _)| rule == "infinite-loop" && *sev == Severity::Warning),
        "a fresh spelling is a different reference each run: {diags:?}"
    );
}

#[test]
fn a_render_level_allocation_is_a_fresh_spelling_too() {
    // `empty` is bound in the render, not in the body, and is a new object on
    // every render: the write changes `s`, the re-render makes a new `empty`,
    // the re-run compares against it — a real loop the body's bindings alone
    // cannot see. The converged env can: `empty` evaluates to `PerRender`.
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [s, setS] = useState(null);
  const empty = {};
  useEffect(() => { if (s !== empty) setS(empty); }, [s]);
  return <div>{s ? 'y' : 'n'}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags
            .iter()
            .any(|(rule, sev, _)| rule == "infinite-loop" && *sev == Severity::Warning),
        "a render-level allocation is fresh every render: {diags:?}"
    );
}

#[test]
fn a_guard_compared_against_an_invariant_spelling_still_settles() {
    // The arm's own case stays: `next` is a prop, the same value on the next
    // run, so once written the guard is dead.
    let src = r#"
import { useState, useEffect } from 'react';
export function C({ next }: { next: { id: number } }) {
  const [s, setS] = useState(null);
  useEffect(() => {
    if (s !== next) setS(next);
  }, [s, next]);
  return <div>{s ? 'y' : 'n'}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags.iter().all(|(rule, _, _)| rule != "infinite-loop"),
        "an invariant spelling settles the guard: {diags:?}"
    );
}

// ── #155: an identity write is not a change ──────────────────────────────────

#[test]
fn writing_the_slots_own_value_back_is_not_a_loop() {
    // The store goes ⊤ through the mount write, so the state read carries a
    // `Versioned` reference beside a ⊤ residue. `setName(name)` stores the
    // slot's own content: React bails out, nothing re-runs.
    let src = r#"
import { useState, useEffect } from 'react';
declare function fetchName(): { name: string };
export function C({ tick }: { tick: number }) {
  const [name, setName] = useState('');
  useEffect(() => { setName(fetchName().name); }, []);
  useEffect(() => { setName(name); }, [name, tick]);
  return <input value={name} />;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags.iter().all(|(rule, _, _)| rule != "infinite-loop"),
        "an identity write is not a change: {diags:?}"
    );
}

#[test]
fn copying_a_top_store_slot_into_another_slot_is_still_a_change() {
    // The same read written into *another* slot keeps its `Maybe`: `copy`
    // takes a new value whenever `name` moves, and `name` moves on `copy` —
    // a real loop that the identity reading must not silence.
    let src = r#"
import { useState, useEffect } from 'react';
declare function fetchName(): { name: any };
export function C() {
  const [name, setName] = useState<any>('');
  const [copy, setCopy] = useState<any>(null);
  useEffect(() => { setName(fetchName().name); }, []);
  useEffect(() => { setCopy(name); }, [name]);
  useEffect(() => { setName({ copy }); }, [copy]);
  return <div/>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags
            .iter()
            .any(|(rule, sev, _)| rule == "infinite-loop" && *sev != Severity::Info),
        "a copy of another slot moves with it: {diags:?}"
    );
}

#[test]
fn a_child_writing_the_parents_own_value_back_is_at_most_a_may_edge() {
    // The twenty shape: `<Child name={name} onNameUpdate={setName} />` and the
    // child's effect calls `onNameUpdate(name)` — the parent's slot, written
    // with the parent's own value for it. An identity in React, but the
    // child reads a prop, and that the prop is exactly the parent's slot is
    // the exactness across components #157 asks for: a write is a change
    // unless proven not to be, so the edge stays, never a Must.
    let src = r#"
import { useState, useEffect } from 'react';
declare function fetchName(): { name: string };
function Child({ name, onNameUpdate }: { name: string; onNameUpdate: (n: string) => void }) {
  useEffect(() => { onNameUpdate(name); }, [name, onNameUpdate]);
  return <input value={name} />;
}
export function Parent() {
  const [name, setName] = useState('');
  useEffect(() => { setName(fetchName().name); }, []);
  return <Child name={name} onNameUpdate={setName} />;
}
"#;
    let result = parse_and_analyze(src);
    let graph = reactant::engine::ChurnGraph::build(&result);
    assert!(
        graph
            .edges
            .iter()
            .all(|e| e.strength == reactant::engine::EdgeStrength::May),
        "an identity through a prop is unproven, never certain: {:?}",
        graph
            .edges
            .iter()
            .map(|e| (e.from, e.to, e.strength))
            .collect::<Vec<_>>()
    );
}

// ── #154: a guard dies under every write of the slot, or not at all ──────────

#[test]
fn two_writes_of_one_slot_that_revive_each_other_are_a_loop() {
    // The fresh write's guard dies under its own write, and the `null` write
    // beside it revives it on the next round: with `cond` true, `s` = null →
    // `{…}` (the last write of the run wins) → the re-run stores null → `{…}`
    // → … The per-site kill read the fresh write as convergent and stayed
    // silent.
    let src = r#"
import { useState, useEffect } from 'react';
export function C({ cond }: { cond: boolean }) {
  const [s, setS] = useState(null);
  useEffect(() => {
    if (cond) setS(null);
    if (!s) setS({ fresh: true });
  }, [s, cond]);
  return <div>{s ? 'y' : 'n'}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags
            .iter()
            .any(|(rule, sev, _)| rule == "infinite-loop" && *sev == Severity::Warning),
        "the null write revives the guard: {diags:?}"
    );
}

#[test]
fn two_guarded_writers_of_one_slot_that_settle_each_others_guard_converge() {
    // Two effects each fetch-once into `s`; either write leaves `s` truthy,
    // so both guards are dead after whichever fires first. The single-site
    // precondition kept both edges and reported the `s → b → s` cycle (#39).
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [s, setS] = useState(null);
  const [b, setB] = useState(null);
  useEffect(() => { if (!s) setS({ from: 'e1' }); }, [b]);
  useEffect(() => { if (!s) setS({ from: 'e2' }); }, [b]);
  useEffect(() => { setB({ from: s }); }, [s]);
  return <div>{s ? 'y' : 'n'}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags
            .iter()
            .all(|(rule, sev, _)| rule != "infinite-loop" || *sev == Severity::Info),
        "either write settles both guards: {diags:?}"
    );
}

#[test]
fn a_fact_of_another_body_is_read_only_through_names_neither_body_binds() {
    // Both effects bind `flag`, to different props. The first fires while its
    // `flag` is truthy, the second while its own is falsy — no contradiction:
    // with `a` truthy and `b` falsy the pair loops (`{…}` → null → `{…}`).
    let src = r#"
import { useState, useEffect } from 'react';
export function C({ a, b }: { a: boolean; b: boolean }) {
  const [s, setS] = useState(null);
  useEffect(() => { const flag = a; if (flag) setS(null); }, [s, a]);
  useEffect(() => { const flag = b; if (!flag && !s) setS({ x: 1 }); }, [s, b]);
  return <div>{s ? 'y' : 'n'}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags
            .iter()
            .any(|(rule, sev, _)| rule == "infinite-loop" && *sev == Severity::Warning),
        "`flag` is two different bindings: {diags:?}"
    );
}

#[test]
fn a_null_returning_updater_at_another_site_revives_the_guard() {
    // `prev => null` stores null, whatever placeholder a functional updater's
    // value used to carry: `!s` holds again after it, and the pair loops.
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [s, setS] = useState(null);
  useEffect(() => { if (!s) setS({ fresh: true }); }, [s]);
  useEffect(() => { if (s) setS(prev => null); }, [s]);
  return <div>{s ? 'y' : 'n'}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags
            .iter()
            .any(|(rule, sev, _)| rule == "infinite-loop" && *sev == Severity::Warning),
        "the updater stores null: {diags:?}"
    );
}

#[test]
fn a_module_name_another_component_writes_holds_nothing() {
    // `D` toggles the module `let` on every change of `s`, so the facts
    // `flag` / `!flag` of the two sites do not contradict across runs: the
    // pair loops (`{…}` → null → `{…}`), and the kill must not read `flag`
    // as a prop just because `C` never writes it.
    let src = r#"
import { useState, useEffect } from 'react';
let flag = true;
function D({ s }: { s: any }) {
  useEffect(() => { flag = !flag; }, [s]);
  return null;
}
export function C() {
  const [s, setS] = useState(null);
  useEffect(() => { if (flag) setS(null); }, [s]);
  useEffect(() => { if (!flag && !s) setS({ x: 1 }); }, [s]);
  return <D s={s} />;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags
            .iter()
            .any(|(rule, sev, _)| rule == "infinite-loop" && *sev == Severity::Warning),
        "a module name another component writes moves: {diags:?}"
    );
}

#[test]
fn props_move_on_a_cycle_that_enters_through_another_edge() {
    // The cycle is P → x → s → P: it enters `Child` through the prop `p`
    // (versioned by the parent's slot) on the x-edge and leaves through the
    // setter prop. The x → s edge is local, yet `p` moves along that cycle,
    // so the facts `p` / `!p` of the two `s` sites prove nothing. Reading
    // them as held killed the edge and lost the cycle.
    let src = r#"
import { useState, useEffect } from 'react';
function Child({ p, onChange }: { p: any; onChange: (v: any) => void }) {
  const [x, setX] = useState(null);
  const [s, setS] = useState(null);
  useEffect(() => { setX({ p }); }, [p]);
  useEffect(() => { if (p && !s) setS({ v: 1 }); }, [x]);
  useEffect(() => { if (!p) setS(null); }, [x]);
  useEffect(() => { onChange(s ? null : { k: 1 }); }, [s]);
  return null;
}
export function Parent() {
  const [p, setP] = useState<any>({ k: 1 });
  return <Child p={p} onChange={setP} />;
}
"#;
    let diags = infinite_loop_diags(src, "Child");
    assert!(
        diags
            .iter()
            .any(|(rule, _, _)| rule == "cross-component-infinite-loop"),
        "the props move on the cycle through `x`: {diags:?}"
    );
}

#[test]
fn a_render_binding_the_body_shadows_proves_nothing_about_the_body_name() {
    // The render binds `flag` to `false`; the body binds its own `flag` to a
    // prop. The value arm used to narrow the render's `false` and read the
    // body's guard as dead — with `enabled` truthy the effect stores a fresh
    // object on every run, a real loop.
    let src = r#"
import { useState, useEffect } from 'react';
export function C({ enabled }: { enabled: boolean }) {
  const [s, setS] = useState(null);
  const flag = false;
  useEffect(() => {
    const flag = enabled;
    if (flag) setS({ x: 1 });
  }, [s, enabled]);
  return <div>{flag ? 'y' : 'n'}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags
            .iter()
            .any(|(rule, sev, _)| rule == "infinite-loop" && *sev == Severity::Warning),
        "the body's `flag` is not the render's: {diags:?}"
    );
}

#[test]
fn a_shadowed_name_read_as_top_leaves_the_other_conjunct_to_settle() {
    // The body's `flag` reads ⊤, not the render's `true`, but `!on` dies once
    // `true` is written: the write fires once (oracle case
    // `guard-on-body-shadowed-render-name-settles`).
    let src = r#"
import { useState, useEffect } from 'react';
export function C({ enabled }: { enabled: boolean }) {
  const [on, setOn] = useState(false);
  const flag = true;
  useEffect(() => {
    const flag = enabled;
    if (flag && !on) setOn(true);
  }, [on]);
  return <div>{flag && on ? 'y' : 'n'}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags
            .iter()
            .all(|(rule, sev, _)| rule != "infinite-loop" || *sev == Severity::Info),
        "`!on` settles whatever the body's `flag` is: {diags:?}"
    );
}

#[test]
fn opposite_facts_on_one_prop_across_two_bodies_prove_convergence() {
    // The same shape over one prop: the first effect fires only while `flag`
    // is truthy, the second only while it is falsy, and a prop holds still
    // across the automatic loop — whichever fires, the other never does.
    let src = r#"
import { useState, useEffect } from 'react';
export function C({ flag }: { flag: boolean }) {
  const [s, setS] = useState(null);
  useEffect(() => { if (flag) setS(null); }, [s, flag]);
  useEffect(() => { if (!flag && !s) setS({ x: 1 }); }, [s, flag]);
  return <div>{s ? 'y' : 'n'}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags
            .iter()
            .all(|(rule, sev, _)| rule != "infinite-loop" || *sev == Severity::Info),
        "a prop holds still, so the two branches exclude each other: {diags:?}"
    );
}

// ── #162: a render write is a site; a remounting child's `[]` effect too ─────

#[test]
fn a_render_phase_write_revives_an_effect_guard() {
    // The render body writes `null` behind `cond`, the effect (no deps array,
    // so it runs at every commit) refills behind `!s`: with `cond` true the
    // pair loops (`{…}` → null → `{…}`, oracle case
    // `render-write-revives-effect-guard-on-a-prop`). The site list used to
    // be built from effect rows alone, so the render write revived nothing
    // and the effect edge was killed. (With `[s]` deps React converges: the
    // reset lands before the commit, which sees `null` twice.)
    let src = r#"
import { useState, useEffect } from 'react';
export function C({ cond }: { cond: boolean }) {
  const [s, setS] = useState(null);
  if (cond && s) setS(null);
  useEffect(() => { if (!s) setS({ fresh: true }); });
  return <div>{s ? 'y' : 'n'}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags
            .iter()
            .any(|(rule, sev, _)| rule == "infinite-loop" && *sev == Severity::Warning),
        "the render write revives the guard: {diags:?}"
    );
}

#[test]
fn a_render_phase_write_that_keeps_the_effect_guard_dead_settles() {
    // The render write is a site, but it stores `2`: the effect's
    // `s === null` dies under both writes, so the effect fires once, and the
    // render guard then dies under the one write left (oracle case
    // `render-write-keeps-effect-guard-dead`).
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [s, setS] = useState<number | null>(null);
  if (s === 1) setS(2);
  useEffect(() => { if (s === null) setS(1); });
  return <div>{s}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags
            .iter()
            .all(|(rule, sev, _)| rule != "infinite-loop" || *sev == Severity::Info),
        "no write revives the effect guard: {diags:?}"
    );
}

#[test]
fn a_child_the_loop_remounts_fires_its_mount_effect_every_round() {
    // `Child` is mounted only while `s` is truthy, and its mount-only effect
    // writes the parent's slot back to `null`: unmount, refill, remount, …
    // A mount-only effect of a component that stays mounted fires once, but
    // a foreign `[]` row is a site of the slot it writes.
    let src = r#"
import { useState, useEffect } from 'react';
function Child({ onReady }: { onReady: (v: any) => void }) {
  useEffect(() => { onReady(null); }, []);
  return <span />;
}
export function Parent() {
  const [s, setS] = useState(null);
  useEffect(() => { if (!s) setS({ fresh: true }); }, [s]);
  return <div>{s ? <Child onReady={setS} /> : null}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "Parent");
    assert!(
        diags
            .iter()
            .any(|(rule, sev, _)| rule == "infinite-loop" && *sev == Severity::Warning),
        "the remounting child's `[]` effect revives the guard: {diags:?}"
    );
}

#[test]
fn a_mount_effect_of_a_component_that_stays_mounted_fires_once() {
    // The same child, mounted behind a guard that holds still across the
    // loop (`ready` is a prop): it mounts once, its `[]` effect writes `null`
    // once, and the parent's refill settles. Not a site.
    let src = r#"
import { useState, useEffect } from 'react';
function Child({ onReady }: { onReady: (v: any) => void }) {
  useEffect(() => { onReady(null); }, []);
  return <span />;
}
export function Parent({ ready }: { ready: boolean }) {
  const [s, setS] = useState(null);
  useEffect(() => { if (!s) setS({ fresh: true }); }, [s]);
  if (!ready) return null;
  return <div><Child onReady={setS} /></div>;
}
"#;
    let diags = infinite_loop_diags(src, "Parent");
    assert!(
        diags
            .iter()
            .all(|(rule, sev, _)| rule != "infinite-loop" || *sev == Severity::Info),
        "a child mounted behind a held guard stays mounted: {diags:?}"
    );
}

#[test]
fn a_mount_effect_of_a_child_kept_through_an_intermediate_fires_once() {
    // `Mid` mounts `Child` on every path and is itself mounted on every path:
    // `stays` holds up the tree (#213), so the foreign `[]` row is not a site
    // and the refill settles (oracle case `kept-child-mount-effect-fires-once`).
    let src = r#"
import { useState, useEffect } from 'react';
function Child({ onReady }: { onReady: (v: boolean) => void }) {
  useEffect(() => { onReady(false); }, []);
  return null;
}
function Mid({ onReady }: { onReady: (v: boolean) => void }) {
  return <Child onReady={onReady} />;
}
export function App() {
  const [s, setS] = useState(true);
  useEffect(() => { if (!s) setS(true); }, [s]);
  return <Mid onReady={setS} />;
}
"#;
    let diags = infinite_loop_diags(src, "App");
    assert!(
        diags
            .iter()
            .all(|(rule, sev, _)| rule != "infinite-loop" || *sev == Severity::Info),
        "a child every ancestor keeps mounted fires its `[]` effect once: {diags:?}"
    );
}

#[test]
fn a_child_keyed_by_the_slot_remounts_with_it() {
    // Mounted on every path, but its `key` reads the slot: React remounts
    // it on every write, and its `[]` effect fires again each time.
    let src = r#"
import { useState, useEffect } from 'react';
function Child({ onReady }: { onReady: (v: any) => void }) {
  useEffect(() => { onReady(null); }, []);
  return <span />;
}
export function Parent() {
  const [s, setS] = useState(null);
  useEffect(() => { if (!s) setS({ fresh: true }); }, [s]);
  return <div><Child key={s ? 'a' : 'b'} onReady={setS} /></div>;
}
"#;
    let diags = infinite_loop_diags(src, "Parent");
    assert!(
        diags
            .iter()
            .any(|(rule, sev, _)| rule == "infinite-loop" && *sev == Severity::Warning),
        "a key read off the slot remounts the child every round: {diags:?}"
    );
}

// ── #158: `new` allocates ────────────────────────────────────────────────────

#[test]
fn a_guard_compared_against_a_new_expression_holds_again_after_the_write() {
    // `new Map()` is a new reference on every run, exactly as `{}` is. Lowered
    // to a plain call it was a spelling the relational arm read as one value
    // across runs, and the loop was silent.
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [s, setS] = useState(null);
  useEffect(() => {
    const m = new Map();
    if (s !== m) setS(m);
  }, [s]);
  return <div>{s ? 'y' : 'n'}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags
            .iter()
            .any(|(rule, sev, _)| rule == "infinite-loop" && *sev == Severity::Warning),
        "`new` allocates on every run: {diags:?}"
    );
}

#[test]
fn an_updater_returning_a_new_expression_is_fresh() {
    // `prev => new Map(prev)` stores a fresh reference every call: a Must
    // self-edge, where the plain-call lowering read it as maybe fresh.
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [s, setS] = useState(new Map());
  useEffect(() => { setS(prev => new Map(prev)); }, [s]);
  return <div>{s.size}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags
            .iter()
            .any(|(rule, sev, _)| rule == "infinite-loop" && *sev == Severity::Error),
        "a `new` in every return of the updater is must-fresh: {diags:?}"
    );
}

// ── #160: a reviver that fires once revives once ─────────────────────────────

#[test]
fn a_reviver_that_resets_its_own_flag_fires_once_per_request() {
    // The twenty shape with state for the flag. The second effect settles
    // its own guard relationally; the deferred `undefined` write revives it,
    // but runs only while `req` holds, which the same pass resets: it fires
    // once per external request, so the pair converges in two rounds.
    let src = r#"
import { useState, useEffect } from 'react';
declare function refetch(): Promise<void>;
export function C({ version }: { version: { id: string } }) {
  const [req, setReq] = useState(false);
  const [seeded, setSeeded] = useState<string | undefined>(undefined);
  useEffect(() => {
    if (!req) return;
    setReq(false);
    void refetch().then(() => { setSeeded(undefined); });
  }, [req]);
  useEffect(() => {
    if (seeded === version.id) return;
    setSeeded(version.id);
  }, [version, seeded]);
  return <div>{seeded}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags
            .iter()
            .all(|(rule, sev, _)| rule != "infinite-loop" || *sev == Severity::Info),
        "the reviver fires once per request: {diags:?}"
    );
}

#[test]
fn a_reviver_that_keeps_its_flag_still_revives() {
    // The same pair without the reset: `req` stays true, the continuation is
    // scheduled on every run of the first effect, and each run of the second
    // re-triggers nothing — but the deferred write and the seeded write
    // alternate for as long as `req` holds. The proof must not read the
    // scheduling guard as dying under a write that never happens.
    let src = r#"
import { useState, useEffect } from 'react';
declare function refetch(): Promise<void>;
export function C({ version }: { version: { id: string } }) {
  const [req] = useState(true);
  const [seeded, setSeeded] = useState<string | undefined>(undefined);
  useEffect(() => {
    if (!req) return;
    void refetch().then(() => { setSeeded(undefined); });
  }, [req, seeded]);
  useEffect(() => {
    if (seeded === version.id) return;
    setSeeded(version.id);
  }, [version, seeded]);
  return <div>{seeded}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags
            .iter()
            .any(|(rule, sev, _)| rule == "infinite-loop" && *sev == Severity::Warning),
        "an unreset flag keeps the reviver alive: {diags:?}"
    );
}

#[test]
fn a_child_also_rendered_from_a_callback_mounts_per_item() {
    // One `Row` on every path, and one per item of a list the loop grows:
    // each round mounts a new `Row`, whose `[]` effect resets `sel`. The
    // direct instance must not vouch for the mapped ones.
    let src = r#"
import { useState, useEffect } from 'react';
function Row({ setSel }: { setSel: (v: any) => void }) {
  useEffect(() => { setSel(null); }, []);
  return <span />;
}
export function Parent() {
  const [sel, setSel] = useState(null);
  const [list, setList] = useState<number[]>([]);
  useEffect(() => { if (!sel) setSel({}); }, [sel]);
  useEffect(() => { if (sel) setList(l => [...l, Date.now()]); }, [sel]);
  return <><Row setSel={setSel} />{list.map(k => <Row key={k} setSel={setSel} />)}</>;
}
"#;
    let diags = infinite_loop_diags(src, "Parent");
    assert!(
        diags
            .iter()
            .any(|(rule, sev, _)| rule == "infinite-loop" && *sev == Severity::Warning),
        "a mapped child mounts once per item the loop adds: {diags:?}"
    );
}

// ── a merge takes its condition (#197) ──────────────────────────────────────

#[test]
fn a_dep_a_state_boolean_selects_closes_the_loop_through_that_boolean() {
    // `v` is `obj` or `null` as `a` says, so toggling `a` moves `v` and the
    // effect re-runs: an infinite loop in React. Read as `Versioned({obj})`
    // alone, the effect had no edge into `a` and the program was an Info.
    let src = r#"
import { useState, useEffect } from 'react';
export function ToggleViaCond() {
  const [a, setA] = useState(false);
  const [obj, setObj] = useState({ k: 1 });
  const v = a ? obj : null;
  useEffect(() => { setA((x) => !x); }, [v]);
  return <div onClick={() => setObj({ k: 2 })}>{String(a)}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "ToggleViaCond");
    assert!(
        diags
            .iter()
            .any(|(rule, sev, _)| rule == "infinite-loop" && *sev == Severity::Warning),
        "the condition of a merge is a trigger of what it selects: {diags:?}"
    );
}

#[test]
fn two_stable_refs_a_state_boolean_chooses_between_still_loop() {
    // `Stable ⊔ Stable` with the choice made by `flag`: `r` switches on
    // every toggle. Abstract equality of the arms is not a shortcut.
    let src = r#"
import { useEffect, useRef, useState } from 'react';
export function RefSwitch() {
  const [flag, setFlag] = useState(false);
  const r1 = useRef(1);
  const r2 = useRef(2);
  const r = flag ? r1 : r2;
  useEffect(() => { setFlag(!flag); }, [r]);
  return <div>{String(flag)}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "RefSwitch");
    assert!(
        diags
            .iter()
            .any(|(rule, sev, _)| rule == "infinite-loop" && *sev == Severity::Warning),
        "two refs selected by a moving boolean are not a stable dep: {diags:?}"
    );
}

#[test]
fn a_selection_a_local_function_makes_in_a_ternary_still_loops() {
    // The ternary sits in a closure the render calls: the merge is in the
    // closure's body, `a` is a captured slot read, and `v` is what the call
    // returns — none of which the render body shows syntactically.
    let src = r#"
import { useEffect, useRef, useState } from 'react';
export function TernSelect() {
  const [a, setA] = useState(false);
  const r1 = useRef(1);
  const r2 = useRef(2);
  const pick = () => (a ? r1 : r2);
  const v = pick();
  useEffect(() => { setA((x) => !x); }, [v]);
  return <div>{String(a)}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "TernSelect");
    assert!(
        diags
            .iter()
            .any(|(rule, sev, _)| rule == "infinite-loop" && *sev == Severity::Warning),
        "a closure's selection is the call's value, and takes `a`: {diags:?}"
    );
}

#[test]
fn a_selection_a_local_function_makes_with_two_returns_still_loops() {
    // Two `return`s in two blocks have no merge block: the function's exit
    // is where they meet, so the returned value takes the guard's condition.
    let src = r#"
import { useEffect, useRef, useState } from 'react';
export function RetSelect() {
  const [a, setA] = useState(false);
  const r1 = useRef(1);
  const r2 = useRef(2);
  const pick = () => { if (a) return r1; return r2; };
  const v = pick();
  useEffect(() => { setA((x) => !x); }, [v]);
  return <div>{String(a)}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "RetSelect");
    assert!(
        diags
            .iter()
            .any(|(rule, sev, _)| rule == "infinite-loop" && *sev == Severity::Warning),
        "a return the other side answers with its own takes `a`: {diags:?}"
    );
}

// ── #188: the batch's last write decides ─────────────────────────────────────

/// The `infinite-loop` severities on `component`, Info aside.
fn loop_severities(src: &str, component: &str) -> Vec<Severity> {
    infinite_loop_diags(src, component)
        .into_iter()
        .filter(|(rule, sev, _)| rule == "infinite-loop" && *sev != Severity::Info)
        .map(|(_, sev, _)| sev)
        .collect()
}

#[test]
fn a_later_write_in_the_same_effect_undoes_the_fresh_one() {
    // The queue ends on `0`, which is the committed state: React bails out.
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [s, setS] = useState<any>(0);
  useEffect(() => { setS({ v: 0 }); setS(0); });
  return <div />;
}
"#;
    let sevs = loop_severities(src, "C");
    assert!(
        !sevs.contains(&Severity::Error),
        "the last write restores the state: {sevs:?}"
    );
}

#[test]
fn a_write_in_another_effect_of_the_commit_undoes_the_fresh_one() {
    // Fuzz seed 1, program 390: both effects run on mount, the second one
    // stores the committed object back.
    let src = r#"
import { useState, useEffect } from 'react';
export function App() {
  const [s0, setS0] = useState({ v: 0 });
  useEffect(() => { setS0((prev) => ({ ...prev, v: Math.min(prev.v + 1, 3) })); }, [s0]);
  useEffect(() => { setS0(s0); });
  return <div />;
}
"#;
    let sevs = loop_severities(src, "App");
    assert!(
        !sevs.contains(&Severity::Error),
        "another effect of the commit restores the state: {sevs:?}"
    );
}

#[test]
fn a_mount_only_write_undoes_a_layout_effects_fresh_one() {
    // Fuzz seed 1, program 792: the layout effect's update is sync, so React
    // flushes the passive `[]` effect before re-rendering, and its
    // `setS0(s0)` joins the batch.
    let src = r#"
import { useState, useEffect, useLayoutEffect } from 'react';
export function App() {
  const [s0, setS0] = useState(() => ({ v: 0 }));
  useEffect(() => { setS0(s0); }, []);
  useLayoutEffect(() => { setS0({ v: 1 + 2 }); }, [s0]);
  return <div />;
}
"#;
    let sevs = loop_severities(src, "App");
    assert!(
        !sevs.contains(&Severity::Error),
        "the mount batch ends on the committed state: {sevs:?}"
    );
}

#[test]
fn a_write_under_the_callbacks_own_guard_is_not_on_every_path() {
    // Fuzz seed 7, program 1125: the call `cb()` is on every path, the write
    // inside it is not.
    let src = r#"
import { useState, useEffect, useCallback } from 'react';
export function App() {
  const [s, setS] = useState({ v: 0 });
  const [n, setN] = useState(0);
  const cb = useCallback(() => { if (n > 5) { setS({ v: 1 }); } }, [n]);
  useEffect(() => { cb(); }, [s]);
  return <div>{n}</div>;
}
"#;
    let sevs = loop_severities(src, "App");
    assert!(
        !sevs.contains(&Severity::Error),
        "a guarded write in a called body is conditional: {sevs:?}"
    );
}

#[test]
fn a_child_its_parent_may_unmount_proves_no_loop() {
    // Fuzz seed 3, program 1366: the parent's mount effect moves the guard the
    // child is rendered under, in the batch that should re-run the child.
    let src = r#"
import { useState, useEffect } from 'react';
function Child() {
  const [s, setS] = useState<number[]>([]);
  useEffect(() => { setS([...s, 1]); }, [s]);
  return <div />;
}
export function App() {
  const [shown, setShown] = useState(true);
  useEffect(() => { setShown(false); }, []);
  return <div>{shown && <Child />}</div>;
}
"#;
    let sevs = loop_severities(src, "Child");
    assert!(
        !sevs.contains(&Severity::Error),
        "the child may be unmounted before it re-renders: {sevs:?}"
    );
}

#[test]
fn a_child_its_parent_keeps_mounted_keeps_the_error() {
    let src = r#"
import { useState, useEffect } from 'react';
function Child() {
  const [s, setS] = useState<number[]>([]);
  useEffect(() => { setS([...s, 1]); }, [s]);
  return <div />;
}
export function App() {
  return <div><Child /></div>;
}
"#;
    let sevs = loop_severities(src, "Child");
    assert!(
        sevs.contains(&Severity::Error),
        "an unconditional child stays mounted: {sevs:?}"
    );
}

#[test]
fn a_child_its_grandparent_may_unmount_proves_no_loop() {
    // #213: `Mid` renders `Child` on every path, but `App` hides `Mid` in its
    // mount batch, and `Child` goes with it. Staying mounted is transitive.
    let src = r#"
import { useState, useEffect } from 'react';
function Child() {
  const [s, setS] = useState<number[]>([]);
  useEffect(() => { setS([...s, 1]); }, [s]);
  return <div />;
}
function Mid() { return <Child />; }
export function App() {
  const [shown, setShown] = useState(true);
  useEffect(() => { setShown(false); }, []);
  return <div>{shown && <Mid />}</div>;
}
"#;
    let sevs = loop_severities(src, "Child");
    assert!(
        !sevs.is_empty() && !sevs.contains(&Severity::Error),
        "the grandparent may unmount the child with its parent: {sevs:?}"
    );
}

#[test]
fn a_prop_an_automatic_write_moves_holds_for_no_proof() {
    // #206: the no-deps effect has no trigger row, but `bump` writes `App`'s
    // slot, which is `p`: the two writes contradict each other on a prop that
    // moves, and React loops through both components.
    let src = r#"
import { useState, useEffect } from 'react';
function Child({ p, bump }: { p: boolean; bump: () => void }) {
  const [s, setS] = useState(false);
  useEffect(() => {
    if (p && !s) setS(true);
    if (!p && s) setS(false);
  });
  useEffect(() => { bump(); }, [s]);
  return <div>{String(s)}</div>;
}
export function App() {
  const [n, setN] = useState(false);
  return <Child p={n} bump={() => setN(!n)} />;
}
"#;
    let diags = infinite_loop_diags(src, "Child");
    assert!(
        diags
            .iter()
            .any(|(rule, sev, _)| rule.ends_with("infinite-loop") && *sev != Severity::Info),
        "the prop moves with the slot `bump` writes: {diags:?}"
    );
}

#[test]
fn a_prop_only_a_handler_moves_holds_across_the_loop() {
    // The same two writes, with `App`'s slot written by a click only: no
    // automatic write moves the prop, and the writes contradict on it.
    let src = r#"
import { useState, useEffect } from 'react';
function Child({ p }: { p: boolean }) {
  const [s, setS] = useState(false);
  useEffect(() => {
    if (p && !s) setS(true);
    if (!p && s) setS(false);
  });
  return <div>{String(s)}</div>;
}
export function App() {
  const [n, setN] = useState(false);
  return <div><button onClick={() => setN(!n)} /><Child p={n} /></div>;
}
"#;
    let sevs = loop_severities(src, "Child");
    assert!(sevs.is_empty(), "the prop holds across the loop: {sevs:?}");
}

/// The cycles of the program graph carried by an effect of `component`.
fn cycles_carried_by(src: &str, component: &str) -> usize {
    let result = parse_and_analyze(src);
    let id = result.component_named(component).unwrap();
    let graph = reactant::engine::ChurnGraph::build(&result);
    graph
        .cycles
        .iter()
        .filter(|c| c.edge_idx.iter().any(|&i| graph.edges[i].component == id))
        .count()
}

#[test]
fn a_fresh_prop_forwarded_by_a_middle_component_closes_a_cycle() {
    // #207: `v` is new at every render of `App`, forwarded by `Mid`; `Leaf`
    // carries no label of `App`'s slot, but its props move whenever `App`'s
    // slot does, and its effect writes that slot.
    let src = r#"
import { useState, useEffect } from 'react';
function Leaf({ v, bump }: { v: object; bump: () => void }) {
  useEffect(() => { bump(); }, [v]);
  return null;
}
function Mid({ v, bump }: { v: object; bump: () => void }) {
  return <Leaf v={v} bump={bump} />;
}
export function App() {
  const [n, setN] = useState(0);
  return <Mid v={{}} bump={() => setN(n + 1)} />;
}
"#;
    assert!(
        cycles_carried_by(src, "Leaf") > 0,
        "App's slot → Leaf's props → App's slot"
    );
}

#[test]
fn a_child_of_a_rekeyed_parent_fires_its_mount_effect_every_round() {
    // #207: `Mid` is re-keyed by `App`'s slot at every write, and `Child` is
    // remounted with it: its `[]` effect fires at every mount.
    let src = r#"
import { useState, useEffect } from 'react';
function Child({ onMount }: { onMount: () => void }) {
  useEffect(() => { onMount(); }, []);
  return null;
}
function Mid({ onMount }: { onMount: () => void }) {
  return <Child onMount={onMount} />;
}
export function App() {
  const [k, setK] = useState(false);
  return <Mid key={String(k)} onMount={() => setK(!k)} />;
}
"#;
    assert!(
        cycles_carried_by(src, "Child") > 0,
        "a remounted child's mount effect is a mount edge"
    );
}

#[test]
fn a_primitive_prop_dep_is_moved_by_the_props_node() {
    // `p` is a number computed from `App`'s slot: no reference label, no
    // trigger row, but the props move it.
    let src = r#"
import { useState, useEffect } from 'react';
function Child({ p, bump }: { p: number; bump: () => void }) {
  useEffect(() => { bump(); }, [p]);
  return null;
}
export function App() {
  const [n, setN] = useState(0);
  return <Child p={n % 2} bump={() => setN(n + 1)} />;
}
"#;
    assert!(cycles_carried_by(src, "Child") > 0);
}

#[test]
fn a_prop_copied_into_child_state_closes_no_cycle() {
    // The props move with `App`'s slot, and `Child` copies one into its own
    // state: an edge into `Child`'s slot, none back into `App`'s.
    let src = r#"
import { useState, useEffect } from 'react';
function Child({ p }: { p: number }) {
  const [local, setLocal] = useState(0);
  useEffect(() => { setLocal(p); }, [p]);
  return <div>{local}</div>;
}
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => { setN(1); }, []);
  return <Child p={n} />;
}
"#;
    assert_eq!(cycles_carried_by(src, "Child"), 0);
    assert!(loop_severities(src, "Child").is_empty());
}

#[test]
fn a_child_every_ancestor_keeps_mounted_keeps_the_error() {
    let src = r#"
import { useState, useEffect } from 'react';
function Child() {
  const [s, setS] = useState<number[]>([]);
  useEffect(() => { setS([...s, 1]); }, [s]);
  return <div />;
}
function Mid() { return <Child />; }
export function App() {
  return <div><Mid /></div>;
}
"#;
    let sevs = loop_severities(src, "Child");
    assert!(
        sevs.contains(&Severity::Error),
        "an unconditional chain of parents keeps the child mounted: {sevs:?}"
    );
}

#[test]
fn a_prop_or_a_memo_over_it_is_not_fresh_at_the_childs_own_renders() {
    // Fuzz seed 1, program 1706: `p` is new at each render of `App` only.
    let src = r#"
import { useState, useEffect, useMemo } from 'react';
function A({ p }: { p: { v: number } }) {
  const [s, setS] = useState({ v: 0 });
  useEffect(() => { setS(p); });
  return <div>{s.v}</div>;
}
function B({ p }: { p: { v: number } }) {
  const [s, setS] = useState({ v: 0 });
  const m = useMemo(() => ({ v: p.v }), [p]);
  useEffect(() => { setS(m); });
  return <div>{s.v}</div>;
}
export function App() {
  return <div><A p={{ v: 1 }} /><B p={{ v: 1 }} /></div>;
}
"#;
    for c in ["A", "B"] {
        let sevs = loop_severities(src, c);
        assert!(
            !sevs.contains(&Severity::Error),
            "{c}: the prop holds while {c} re-renders alone: {sevs:?}"
        );
    }
}

#[test]
fn a_memo_over_a_fresh_own_dep_stays_fresh() {
    // The dep is allocated by the component itself: the memo recomputes on
    // every render, and the loop is certain.
    let src = r#"
import { useState, useEffect, useMemo } from 'react';
export function C() {
  const [s, setS] = useState({ v: 0 });
  const m = useMemo(() => ({ v: 1 }), [{}]);
  useEffect(() => { setS(m); });
  return <div />;
}
"#;
    let sevs = loop_severities(src, "C");
    assert!(
        sevs.contains(&Severity::Error),
        "a memo over its own fresh dep is fresh: {sevs:?}"
    );
}

// ── The re-run class (#189, #201, #203, #212) ────────────────────────────────

#[test]
fn an_unreadable_deps_argument_is_a_possible_loop_never_a_certain_one() {
    // #212: the list is empty, the effect runs once and React settles. The
    // engine cannot read it, so the effect only may re-run after every render.
    let src = r#"
import { useState, useEffect } from 'react';
const DEPS: unknown[] = [];
export function C() {
  const [s, setS] = useState({});
  useEffect(() => { setS({}); }, DEPS);
  return <div />;
}
"#;
    let diags = infinite_loop_diags(src, "C");
    assert!(
        diags.iter().all(|(_, s, _)| *s != Severity::Error),
        "an unreadable list proves no re-run: {diags:?}"
    );
    assert!(
        diags.iter().any(|(r, s, m)| r == "infinite-loop"
            && *s == Severity::Warning
            && m.contains("deps argument the analysis cannot read")
            && !m.contains("no dependency array")),
        "it may still re-run after every render: {diags:?}"
    );
}

#[test]
fn a_fresh_dep_and_a_fresh_write_are_the_no_deps_error() {
    // #189: `opts` is a new object at every render, so the effect runs after
    // every commit, as surely as with no deps array, and every run stores a
    // new reference.
    for deps in ["", ", [opts]", ", [s, opts]"] {
        let src = format!(
            r#"
import {{ useState, useEffect }} from 'react';
export function C() {{
  const [s, setS] = useState<any>(0);
  const opts = {{ v: 0 }};
  useEffect(() => {{ setS([]); }}{deps});
  return <div>{{String(s)}}</div>;
}}
"#
        );
        let sevs = loop_severities(&src, "C");
        assert!(sevs.contains(&Severity::Error), "deps `{deps}`: {sevs:?}");
    }
}

#[test]
fn a_fresh_dep_and_a_conditional_fresh_write_are_a_warning() {
    // The re-run is certain, the write is not on all paths.
    let src = r#"
import { useState, useEffect } from 'react';
export function C({ flag }) {
  const [s, setS] = useState({});
  const opts = { v: 0 };
  useEffect(() => { if (flag) setS({}); }, [opts]);
  return <div />;
}
"#;
    let sevs = loop_severities(src, "C");
    assert!(sevs.contains(&Severity::Warning), "{sevs:?}");
    assert!(!sevs.contains(&Severity::Error), "{sevs:?}");
}

#[test]
fn a_fresh_prop_dep_is_no_certain_rerun() {
    // The parent allocates `opts`, but the child re-renders alone on its own
    // write with the same props: the dep holds, the effect runs once. The
    // value domain reads the prop as fresh (#199), so the re-run is possible.
    let src = r#"
import { useState, useEffect } from 'react';
export function Parent() {
  return <C opts={{ a: 1 }} />;
}
function C({ opts }: { opts: object }) {
  const [s, setS] = useState({});
  useEffect(() => { setS({}); }, [opts]);
  return <div />;
}
"#;
    let sevs = loop_severities(src, "C");
    assert!(!sevs.contains(&Severity::Error), "{sevs:?}");
}

#[test]
fn a_fresh_prop_dep_is_worded_as_new_at_the_parent_s_renders() {
    // #229: the engine's certainty, not the reason's, picks the verb.
    for (params, decl, clause, verb) in [
        (
            "{ data }: { data: object }",
            "",
            "a new reference whenever its parent re-renders",
            "so it may re-run after every render",
        ),
        (
            "",
            "const data = {};",
            "a new reference every render",
            "so it re-runs after every render",
        ),
    ] {
        let src = format!(
            r#"
import {{ useState, useEffect }} from 'react';
export function Parent() {{
  return <C data={{{{}}}} />;
}}
function C({params}) {{
  {decl}
  const [n, setN] = useState(false);
  useEffect(() => {{ setN(!n); }}, [data]);
  return <div>{{String(n)}}</div>;
}}
"#
        );
        let diags = infinite_loop_diags(&src, "C");
        assert!(
            diags
                .iter()
                .any(|(_, _, m)| m.contains(clause) && m.contains(verb)),
            "`{decl}`: {diags:?}"
        );
    }
}

#[test]
fn a_fresh_dep_bound_on_two_paths_is_a_possible_loop() {
    // `o` is a new object on either path, so React re-runs the effect after
    // every commit; a name bound twice is not certified fresh at the call, so
    // the loop is a Warning rather than silence.
    let src = r#"
import { useState, useEffect } from 'react';
export function C({ c }) {
  const [s, setS] = useState<any>(0);
  let o;
  if (c) { o = { a: 1 }; } else { o = { b: 1 }; }
  useEffect(() => { setS([]); }, [o]);
  return <div>{String(s)}</div>;
}
"#;
    let sevs = loop_severities(src, "C");
    assert!(sevs.contains(&Severity::Warning), "{sevs:?}");
    assert!(!sevs.contains(&Severity::Error), "{sevs:?}");
}

#[test]
fn a_ref_contents_dep_the_effect_reassigns_is_a_possible_loop() {
    // #201: the effect stores a new object in `ref.current` and flips `t`:
    // the dep differs after every commit.
    let src = r#"
import { useState, useEffect, useRef } from 'react';
export function C() {
  const ref = useRef<object>({});
  const [t, setT] = useState(false);
  useEffect(() => { ref.current = {}; setT(!t); }, [ref.current]);
  return <div>{String(t)}</div>;
}
"#;
    let sevs = loop_severities(src, "C");
    assert!(sevs.contains(&Severity::Warning), "{sevs:?}");
    assert!(!sevs.contains(&Severity::Error), "{sevs:?}");
}

#[test]
fn a_primitive_dep_computed_from_the_written_slot_is_a_possible_loop() {
    // #203: `!on` moves with `on`, which the effect flips at every run.
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [on, setOn] = useState(false);
  useEffect(() => { setOn(!on); }, [!on]);
  return <div>{String(on)}</div>;
}
"#;
    let sevs = loop_severities(src, "C");
    assert!(sevs.contains(&Severity::Warning), "{sevs:?}");
}

#[test]
fn every_write_fresh_keeps_the_error() {
    // Two fresh writes: whichever runs last, the slot changes.
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [s, setS] = useState({ v: 0 });
  useEffect(() => { setS({ v: 1 }); }, [s]);
  useEffect(() => { setS({ v: 2 }); }, []);
  return <div />;
}
"#;
    let sevs = loop_severities(src, "C");
    assert!(
        sevs.contains(&Severity::Error),
        "every write stores a new reference: {sevs:?}"
    );
}

// ── `Change::Never` / `Once` are must facts (#205, #208, #210) ───────────────

#[test]
fn a_cleanup_writing_back_its_own_read_alternates_with_a_mount_write() {
    // The cleanup of render `j` stores `x_j` over the mount write's 1: 0, 1,
    // 0… React loops (#205).
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [x, setX] = useState(0);
  useEffect(() => { setX(1); }, []);
  useEffect(() => { return () => { setX(x); }; }, [x]);
  return <div>{x}</div>;
}
"#;
    assert!(!loop_severities(src, "C").is_empty());
}

#[test]
fn a_slot_every_write_of_which_stores_its_own_read_keeps_its_initial_value() {
    // A sync, a deferred and a cleanup write of `x`'s own read: each stores
    // a value the slot held, so it only ever holds its first object (#223).
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [x, setX] = useState({ v: 0 });
  useEffect(() => {
    setX(x);
    Promise.resolve().then(() => setX(x));
    return () => { setX(x); };
  });
  return <div>{x.v}</div>;
}
"#;
    let sevs = loop_severities(src, "C");
    assert!(sevs.is_empty(), "{sevs:?}");
}

#[test]
fn a_slot_with_one_write_of_something_else_leaves_its_initial_value() {
    // A third write stores a new object, a handler writes a constant, the
    // setter reaches a callee no row describes: the stale reads are no longer
    // the initial value (#223, #205).
    for extra in [
        "useEffect(() => { setX({ v: 1 }); }, []);",
        "const h = <button onClick={() => setX({ v: 1 })} />;",
        "useEffect(() => { register(setX); }, []);",
    ] {
        let src = format!(
            r#"
import {{ useState, useEffect }} from 'react';
import {{ register }} from 'ext';
export function C() {{
  const [x, setX] = useState({{ v: 0 }});
  {extra}
  useEffect(() => {{
    Promise.resolve().then(() => setX(x));
    return () => {{ setX(x); }};
  }}, [x]);
  return <div>{{x.v}}</div>;
}}
"#
        );
        assert!(!loop_severities(&src, "C").is_empty(), "{extra}");
    }
}

#[test]
fn a_name_bound_to_the_read_on_one_path_is_not_an_identity_write() {
    // `d` is `s` only when the guard fails; it never does (#210).
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [s, setS] = useState({ n: 0 });
  let d = s;
  if (s.n === 0) d = { n: 0 };
  useEffect(() => { setS(d); }, [s]);
  return <div />;
}
"#;
    assert!(!loop_severities(src, "C").is_empty());
}

#[test]
fn zero_and_negative_zero_alternate() {
    // `Object.is(0, -0)` is false: each write moves the slot off the other's
    // value, and React loops (#208).
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [s, setS] = useState(1);
  useEffect(() => { if (Object.is(s, 0)) setS(-0); else setS(0); }, [s]);
  return <div>{s}</div>;
}
"#;
    assert!(!loop_severities(src, "C").is_empty());
}

// ── The convergence kills check their premises (#204, #209, #218, #222) ─────

#[test]
fn a_call_that_allocates_is_no_function_of_its_inputs() {
    // `F.make(a)` returns a new object on every re-run, whatever `b` did:
    // the change of `b` is an edge into `y` (#218).
    let src = r#"
import { useState, useEffect } from 'react';
const F = { make: (v: number) => ({ v }) };
export function C() {
  const [a] = useState(0);
  const [b, setB] = useState(false);
  const [y, setY] = useState<any>(null);
  useEffect(() => { setY(F.make(a)); }, [a, b]);
  useEffect(() => { setB(!b); }, [y]);
  return <div />;
}
"#;
    assert!(!loop_severities(src, "C").is_empty());
}

#[test]
fn a_relational_guard_settles_only_while_the_written_expression_holds() {
    // `s === t` after the write, until the second effect moves `t` (#209).
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [s, setS] = useState(false);
  const [t, setT] = useState(false);
  useEffect(() => { if (s !== t) setS(t); }, [s, t]);
  useEffect(() => { setT(!s); }, [s]);
  return <div />;
}
"#;
    assert!(!loop_severities(src, "C").is_empty());
}

#[test]
fn a_read_that_is_not_a_dep_carries_its_own_edge() {
    // `a` moves without re-running the first effect, and the re-run `b`
    // causes stores the new `a` (#204).
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [a, setA] = useState(false);
  const [b, setB] = useState(false);
  const [y, setY] = useState<boolean | null>(null);
  useEffect(() => { setY(a); }, [b]);
  useEffect(() => { setA(!a); setB(!b); }, [y]);
  return <div />;
}
"#;
    assert!(!loop_severities(src, "C").is_empty());
}

#[test]
fn a_dep_rooted_at_a_one_arm_alias_is_no_member_of_the_slot() {
    // On the arm that runs, `d.name` is `data.slug`, which the spread
    // update overwrites (#222).
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [data, setData] = useState({ name: "", slug: "" });
  const d = data.slug.length >= 0 ? { name: data.slug } : data;
  useEffect(() => {
    setData((prev) => ({ ...prev, slug: prev.slug + "x" }));
  }, [d.name]);
  return <div />;
}
"#;
    assert!(!loop_severities(src, "C").is_empty());
}

#[test]
fn a_guard_on_a_one_arm_alias_is_not_settled_by_the_write() {
    // `d` is `null` while `c` is false: the guard never dies (#222).
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [s, setS] = useState<any>(null);
  const [c] = useState(false);
  const d = c ? s : null;
  useEffect(() => { if (d === null) setS({ n: 1 }); }, [s]);
  return <div />;
}
"#;
    assert!(!loop_severities(src, "C").is_empty());
}

#[test]
fn a_guard_on_a_name_the_body_rebinds_is_not_settled_by_the_write() {
    // The guard reads the body's `s`, not the slot (#222).
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [s, setS] = useState<any>(null);
  useEffect(() => { let s = null; if (s === null) setS({ n: 1 }); }, [s]);
  return <div />;
}
"#;
    assert!(!loop_severities(src, "C").is_empty());
}

#[test]
fn a_write_of_a_one_arm_alias_reads_every_arm() {
    // `d` is `t` while `c` is false: the write reads `t`, not only `s`
    // (#222, through #204's read edges).
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [c] = useState(false);
  const [s] = useState(false);
  const [t, setT] = useState(false);
  const [b, setB] = useState(false);
  const [y, setY] = useState<boolean | null>(null);
  const d = c ? s : t;
  useEffect(() => { setY(d); }, [b, s]);
  useEffect(() => { setT(!t); setB(!b); }, [y]);
  return <div />;
}
"#;
    assert!(!loop_severities(src, "C").is_empty());
}

// ── A re-run that holds through one call site (#237) ──────────────────────────

const ONE_FRESH_SITE: &str = r#"
import { useState, useEffect } from 'react';
const CONST = { a: 1 };
function Child({ opts }: { opts: object }) {
  const [n, setN] = useState({});
  useEffect(() => { setN({ ...n }); }, [opts]);
  return <div />;
}
export function Fresh() {
  return <Child opts={{ a: 2 }} />;
}
"#;

#[test]
fn a_dep_fresh_through_one_call_site_reruns_the_effect_there() {
    // A second element hands `opts` a constant: the join of the two is not
    // a new reference every render, but through `<Fresh>` it is, and the
    // effect re-runs there as it does when `<Fresh>` alone renders it. The
    // finding names that parent, at Warning: the other one does not.
    let joined =
        format!("{ONE_FRESH_SITE}export function Still() {{ return <Child opts={{CONST}} />; }}\n");
    for src in [ONE_FRESH_SITE, joined.as_str()] {
        let d = infinite_loop_diags(src, "Child");
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].1, Severity::Warning, "{d:?}");
    }
    let d = infinite_loop_diags(&joined, "Child");
    assert!(d[0].2.contains("whenever `<Fresh>` renders it"), "{d:?}");
    assert!(!d[0].2.contains("Still"), "{d:?}");
}

#[test]
fn a_dep_stable_at_every_call_site_reruns_nothing() {
    let src = r#"
import { useState, useEffect } from 'react';
const A = { a: 1 };
const B = { b: 1 };
function Child({ opts }: { opts: object }) {
  const [n, setN] = useState({});
  useEffect(() => { setN({ ...n }); }, [opts]);
  return <div />;
}
export function P() { return <Child opts={A} />; }
export function Q() { return <Child opts={B} />; }
"#;
    assert!(infinite_loop_diags(src, "Child").is_empty());
}

#[test]
fn a_call_returned_setter_in_a_closure_nested_in_an_effect_loops() {
    // #246: `get()(x)` in a `forEach` callback, a `.then` continuation, a
    // closure under a memo or a callback the effect runs: the temp lives in
    // a body with no per-block envs, read off a run of it. A possible loop
    // (the callback may run 0 times, the continuation later), never an
    // Error; and none when `get()` may be a no-op or the closure never runs.
    let comp = |decl: &str, effect: &str| {
        format!(
            r#"
            import {{ useState, useEffect, useMemo, useCallback }} from "react";
            function App({{ c }}) {{
              const [v, setV] = useState(0);
              const get = () => setV;
              const maybe = () => (c ? setV : (x) => {{}});
              {decl}
              useEffect(() => {{ {effect} }});
              return <div>{{v}}</div>;
            }}
            "#
        )
    };
    for (decl, effect) in [
        ("", "[1].forEach(() => get()(v + 1));"),
        ("", "Promise.resolve().then(() => get()(v + 1));"),
        ("", "[1].forEach(() => { const s = get(); s(v + 1); });"),
        (
            "const run = useMemo(() => () => get()(v + 1), [v]);",
            "run();",
        ),
        (
            "const bump = useCallback(() => { [1].forEach(() => get()(v + 1)); }, [v]);",
            "bump();",
        ),
        ("", "[1].forEach(() => maybe()(v + 1));"),
    ] {
        let diags = infinite_loop_diags(&comp(decl, effect), "App");
        assert!(
            diags
                .iter()
                .any(|(r, s, _)| r == "infinite-loop" && *s == Severity::Warning),
            "{decl} {effect}: {diags:?}"
        );
        assert!(
            diags.iter().all(|(_, s, _)| *s != Severity::Error),
            "{decl} {effect}: {diags:?}"
        );
    }
    let never = infinite_loop_diags(&comp("", "const later = () => get()(v + 1);"), "App");
    assert!(never.is_empty(), "{never:?}");
}

#[test]
fn a_guard_on_a_member_of_the_slot_dies_under_the_written_literal() {
    // `{ n: 1 }` leaves `1` where the guard wants `0` (#244): through a
    // member read, a render destructuring and a body destructuring.
    for (decl, effect) in [
        ("", "if (s.n === 0) setS({ n: 1 });"),
        ("const { n } = s;", "if (n === 0) setS({ n: 1 });"),
        ("", "const { n } = s; if (0 === n) setS({ n: 1 });"),
        ("", "if (s.n < 1) setS({ n: 1 });"),
        // An allocation at the member is truthy and not nullish (#228).
        ("", "if (!s.m) setS({ n: 1, m: new Map() });"),
        ("", "if (s.m == null) setS({ n: 1, m: [] });"),
    ] {
        let src = format!(
            r#"
import {{ useState, useEffect }} from 'react';
export function C() {{
  const [s, setS] = useState({{ n: 0 }});
  {decl}
  useEffect(() => {{ {effect} }}, [s]);
  return <div />;
}}
"#
        );
        let sevs = loop_severities(&src, "C");
        assert!(sevs.is_empty(), "{decl} {effect}: {sevs:?}");
    }
}

#[test]
fn a_guard_on_a_member_of_the_slot_lives_when_the_write_does_not_kill_it() {
    // The member written back, a member the literal does not write, a value
    // that is no literal, another site writing the member back, and a body
    // name a closure may reassign: no proof (#244).
    for (decl, effect) in [
        ("const { n } = s;", "if (n === 0) setS({ n: 0 });"),
        ("", "if (s.n === 0) setS({ m: 1 });"),
        ("", "if (s.n === 0) setS({ ...s, n: s.n });"),
        (
            "",
            "if (s.n === 0) setS({ n: 1 }); if (s.n === 1) setS({ n: 0 });",
        ),
        (
            "",
            "let { n } = s; [1].forEach(() => { n = 0; }); if (n === 0) setS({ n: 1 });",
        ),
    ] {
        let src = format!(
            r#"
import {{ useState, useEffect }} from 'react';
export function C() {{
  const [s, setS] = useState<any>({{ n: 0 }});
  {decl}
  useEffect(() => {{ {effect} }}, [s]);
  return <div />;
}}
"#
        );
        let sevs = loop_severities(&src, "C");
        assert!(!sevs.is_empty(), "{decl} {effect}");
    }
}

/// A component whose second effect is killed by the member arm, beside a
/// body `other` that may write into the slot's object in place.
fn member_mutation_src(other: &str, guarded: &str) -> String {
    format!(
        r#"
import {{ useState, useEffect }} from 'react';
export function C({{ id }}: {{ id: string }}) {{
  const [s, setS] = useState<any>({{ ok: false, id: "", n: 0 }});
  useEffect(() => {{ {other} }});
  useEffect(() => {{ {guarded} }}, [s]);
  return <div />;
}}
"#
    )
}

#[test]
fn a_member_write_into_the_slot_object_revives_a_member_guard() {
    // The guard is dead under the setter's literal, but another body writes
    // the member back in place: through the slot, an alias, a computed
    // constant key, a `delete`, a mutating call, a functional updater's
    // parameter, and for the relational arm as well (#252).
    let kill = "if (!s.ok) setS({ ok: true });";
    for (other, guarded) in [
        ("s.ok = false;", kill),
        ("const t = s; t.ok = false;", kill),
        ("s['ok'] = false;", kill),
        ("delete s.ok;", kill),
        ("Object.assign(s, { ok: false });", kill),
        ("setS((p: any) => { p.ok = false; return p; });", kill),
        ("s.ok = id;", kill),
        ("s.id = 'x';", "if (s.id !== id) setS({ id, ok: true });"),
        (
            "let n: any = s; while (n.next) n = n.next; n.ok = false;",
            "if (!s.next.ok) setS({ next: { ok: true } });",
        ),
    ] {
        let sevs = loop_severities(&member_mutation_src(other, guarded), "C");
        assert!(!sevs.is_empty(), "{other} {guarded}");
        assert!(!sevs.contains(&Severity::Error), "{other}: {sevs:?}");
    }
}

#[test]
fn a_member_write_that_keeps_the_guard_dead_is_no_reviver() {
    // The write stores the killing value, or moves another member (#252).
    for other in ["s.ok = true;", "s.n = 1;", "s.n++;"] {
        let src = member_mutation_src(other, "if (!s.ok) setS({ ok: true, n: 0 });");
        let sevs = loop_severities(&src, "C");
        assert!(sevs.is_empty(), "{other}: {sevs:?}");
    }
}

#[test]
fn a_parameter_default_that_writes_state_is_a_write() {
    // `go()` omits `v`, so its default runs and stores a new object into the
    // slot the effect's deps read.
    let src = r#"
import { useState, useEffect } from 'react';
export function C() {
  const [s, setS] = useState({});
  useEffect(() => {
    const go = (v = setS({})) => v;
    go();
  }, [s]);
  return <div />;
}
"#;
    assert!(!loop_severities(src, "C").is_empty());
}

/// A component whose no-deps effect calls `call`, after `decl`.
fn member_callee_src(decl: &str, call: &str) -> String {
    format!(
        r#"
import {{ useState, useEffect }} from 'react';
export function C({{ extra, k }}: {{ extra: any; k: string }}) {{
  const [n, setN] = useState(0);
  {decl}
  useEffect(() => {{ {call} }});
  return <div />;
}}
"#
    )
}

#[test]
fn a_member_copied_by_a_spread_or_stored_under_a_computed_key_is_called() {
    // The closure reaches the call through a spread of a known object, over a
    // member written before it, through a computed key no literal spells, a
    // computed key the destructuring reads (#76). An unknown spread keeps
    // the member written before it possible, as does a computed key that may
    // name it: a warning, never a certainty. So does a destructuring default
    // the member leaves `undefined` (#256). Where the call surely reaches it,
    // the counter is a certain loop (#144) and may be an Error.
    for (decl, call, may) in [
        ("const { inc = INC } = extra;", "inc();", true),
        (
            "const { inc = INC } = {} as { inc?: () => void };",
            "inc();",
            true,
        ),
        (
            "const b = { inc: INC }; const api = { ...b, x: 1 };",
            "api.inc();",
            false,
        ),
        (
            "const api = { inc: () => {}, ...{ inc: INC } };",
            "api.inc();",
            false,
        ),
        (
            "const key = 'inc'; const api = { [key]: INC };",
            "api.inc();",
            false,
        ),
        ("const api = { [1]: INC };", "api[1]();", false),
        (
            "const key = 'inc'; const { [key]: f } = { inc: INC };",
            "f();",
            false,
        ),
        ("const api = { inc: INC, ...extra };", "api.inc();", true),
        (
            "const api = { inc: () => {}, [k]: INC };",
            "api.inc();",
            true,
        ),
    ] {
        let decl = decl.replace("INC", "() => setN(n + 1)");
        let sevs = loop_severities(&member_callee_src(&decl, call), "C");
        assert!(!sevs.is_empty(), "{decl} {call}");
        assert!(
            !(may && sevs.contains(&Severity::Error)),
            "{decl}: {sevs:?}"
        );
    }
}

/// The negative: the member is defined, so the default never runs and no
/// value of the test takes its side (#256, #255).
#[test]
fn a_destructuring_default_the_member_overrides_is_not_called() {
    let decl = "const { inc = () => setN(n + 1) } = { inc: () => {} };";
    let sevs = loop_severities(&member_callee_src(decl, "inc();"), "C");
    assert!(sevs.is_empty(), "{sevs:?}");
}

#[test]
fn a_member_a_spread_of_a_known_object_overrides_is_gone() {
    // The spread writes `inc` over the closure: the call runs the no-op (#76).
    let decl = "const api = { inc: () => setN(n + 1), ...{ inc: () => {} } };";
    let sevs = loop_severities(&member_callee_src(decl, "api.inc();"), "C");
    assert!(sevs.is_empty(), "{sevs:?}");
}

// ── #254: a write in a closure the passes never run moves its slot ──────────

/// `runNow` and `useRun` are code the analysis does not see; the closure
/// handed to each writes `k = 1`, so `setN(n + k)` grows `n` on every render.
/// The write's timing is unknown, so the slot only *may* be 1: a Warning.
/// While the write was lost, `k` stayed 0 and `setN(n + k)` read as a no-op.
#[test]
fn a_write_in_an_escaped_closure_feeds_the_loop() {
    let src = r#"
import { useState, useEffect } from 'react';
import { runNow, useRun } from 'ext';
export function Callee() {
  const [k, setK] = useState(0);
  const [n, setN] = useState(0);
  useEffect(() => { runNow(() => setK(1)); }, []);
  useEffect(() => { setN(n + k); });
  return <div>{n}</div>;
}
export function HookArg() {
  const [k, setK] = useState(0);
  const [n, setN] = useState(0);
  useRun({ onRow: () => setK(1) });
  useEffect(() => { setN(n + k); });
  return <div>{n}</div>;
}
"#;
    for c in ["Callee", "HookArg"] {
        let diags = infinite_loop_diags(src, c);
        assert!(
            diags.iter().any(|(_, s, _)| *s == Severity::Warning)
                && !diags.iter().any(|(_, s, _)| *s == Severity::Error),
            "{c}: {diags:?}"
        );
    }
}

/// The negative: the escaped closure writes the value the slot holds, so
/// `setN(n + k)` stays the bail-out `setN(n)`.
#[test]
fn an_escaped_closure_writing_the_held_value_feeds_nothing() {
    let src = r#"
import { useState, useEffect } from 'react';
import { runNow } from 'ext';
export function App() {
  const [k, setK] = useState(0);
  const [n, setN] = useState(0);
  useEffect(() => { runNow(() => setK(0)); }, []);
  useEffect(() => { setN(n + k); });
  return <div>{n}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "App");
    assert!(diags.is_empty(), "{diags:?}");
}

// ── #286: a closure an unknown child holds calls a setter through a member ───

/// `Primitive.Root` is no component the analysis knows, so the closure it
/// receives may run at any time, and the setter it calls — the tuple's
/// `t[1]` — may write `v` anything. While the escape resolved only names and
/// `obj.field` callees, `v` stayed 0, `if (v > 0)` stayed false, and the loop
/// read as `verified`. A possible write: a Warning.
#[test]
fn a_member_call_in_a_closure_an_unknown_child_holds_feeds_the_loop() {
    let src = r#"
import { useState, useEffect } from 'react';
export function App() {
  const [v, setV] = useState(0);
  const t = [v, setV];
  useEffect(() => { if (v > 0) setV(v + 1); }, [v]);
  return <Primitive.Root api={{ run: () => t[1](1) }} />;
}
"#;
    let diags = infinite_loop_diags(src, "App");
    assert!(
        diags.iter().any(|(_, s, _)| *s == Severity::Warning)
            && !diags.iter().any(|(_, s, _)| *s == Severity::Error),
        "{diags:?}"
    );
}

// ── #289: a closure an unknown child holds runs its whole body ──────────────

/// `App` with `Primitive.Root`, which the analysis does not resolve, handed a
/// closure that runs `body`, and an effect whose write needs `v` past `min`.
fn unknown_child_holding(body: &str, min: u32) -> String {
    format!(
        r#"
import {{ useState, useEffect }} from 'react';
export function App() {{
  const [v, setV] = useState(0);
  const t = [v, setV];
  const bump = () => setV(1);
  useEffect(() => {{ if (v > {min}) setV(v + 1); }}, [v]);
  return <Primitive.Root api={{{{ run: () => {{ {body} }} }}}} />;
}}
"#
    )
}

/// The closure's write goes through a name its body binds, a destructuring
/// of the tuple, or a render function it calls: the escape walk resolves the
/// callees it reads without running the body, so none was a setter there and
/// the loop read as `verified`. The closure now escapes and runs with the
/// handlers. The child may never call it, so the loop is only possible: a
/// Warning, never an Error.
#[test]
fn a_closure_an_unknown_child_holds_runs_its_body() {
    for body in ["const s = setV; s(1);", "const [, s] = t; s(1);", "bump();"] {
        let diags = infinite_loop_diags(&unknown_child_holding(body, 0), "App");
        assert!(
            diags.iter().any(|(_, s, _)| *s == Severity::Warning)
                && !diags.iter().any(|(_, s, _)| *s == Severity::Error),
            "{body}: {diags:?}"
        );
    }
}

/// The escape walk's mark stays the fallback: a setter it finds in the
/// closure still writes its slot with any value, though a run of the body
/// stores only 1 — so `v > 5` is still reachable, as before #289.
#[test]
fn the_escape_walk_still_marks_what_it_finds_with_any_value() {
    let diags = infinite_loop_diags(&unknown_child_holding("t[1](1);", 5), "App");
    assert!(
        diags.iter().any(|(_, s, _)| *s == Severity::Warning)
            && !diags.iter().any(|(_, s, _)| *s == Severity::Error),
        "{diags:?}"
    );
}

// ── #291: a setter handed to a callee that calls it ─────────────────────────

/// `App` whose effect, on `[v]`, runs `body`; `decl` sits at module level.
fn effect_running(decl: &str, body: &str) -> String {
    format!(
        r#"
import {{ useState, useEffect }} from 'react';
{decl}
export function App() {{
  const [v, setV] = useState(0);
  useEffect(() => {{ {body} }}, [v]);
  return <div>{{v}}</div>;
}}
"#
    )
}

/// The setter is never called by name: an array method, a promise's `then`,
/// or a function it is handed to calls it with the value it supplies, so the
/// effect stores `v + 1` at every run; so does the closure an unknown child
/// holds. What the callee passes is no expression of the site: the write may
/// change the slot, a Warning.
#[test]
fn a_setter_a_callee_calls_is_a_write() {
    let each = "function each(items, fn) { items.forEach(fn); }";
    let sources = [
        effect_running("", "[v + 1].forEach(setV);"),
        effect_running("", "Promise.resolve(v + 1).then(setV);"),
        effect_running(each, "each([v + 1], setV);"),
        unknown_child_holding("[1].forEach(setV);", 0),
    ];
    for src in sources {
        let diags = infinite_loop_diags(&src, "App");
        assert!(
            diags.iter().any(|(_, s, _)| *s == Severity::Warning)
                && !diags.iter().any(|(_, s, _)| *s == Severity::Error),
            "{src}: {diags:?}"
        );
    }
}

/// The negative: a setter stored, never called, writes nothing.
#[test]
fn a_setter_stored_and_never_called_writes_nothing() {
    let src = effect_running("", "const keep = [setV]; const box = { set: setV };");
    let diags = infinite_loop_diags(&src, "App");
    assert!(diags.is_empty(), "{diags:?}");
}

// ── #253: a closure reached through a local array or a local higher-order fn ─

/// The closure runs in the effect, every run: through the array's entries an
/// array method passes its callback, or through the parameter a local
/// function is called with. The first call is not surely of that one
/// closure, so the loop is a Warning; so is its conditional twin. The local
/// function is handed the closure and nothing else is (#485): its parameter's
/// call is surely of it, an Error.
#[test]
fn a_closure_run_through_an_array_or_a_parameter_feeds_the_loop() {
    let src = r#"
import { useState, useEffect } from 'react';
export function Named() {
  const [n, setN] = useState(0);
  const fs = [() => setN(n + 1)];
  useEffect(() => { fs.forEach((f) => f()); });
  return <div>{n}</div>;
}
export function Literal() {
  const [n, setN] = useState(0);
  useEffect(() => { [() => setN(n + 1)].forEach((f) => f()); });
  return <div>{n}</div>;
}
export function Param() {
  const [n, setN] = useState(0);
  const f = (g: () => void) => g();
  useEffect(() => { f(() => setN(n + 1)); });
  return <div>{n}</div>;
}
export function Guarded({ on }: { on: boolean }) {
  const [n, setN] = useState(0);
  const fs = [() => setN(n + 1)];
  useEffect(() => { if (on) fs.forEach((f) => f()); });
  return <div>{n}</div>;
}
"#;
    for c in ["Named", "Literal", "Guarded"] {
        let diags = infinite_loop_diags(src, c);
        assert!(
            diags.iter().any(|(_, s, _)| *s == Severity::Warning)
                && !diags.iter().any(|(_, s, _)| *s == Severity::Error),
            "{c}: {diags:?}"
        );
    }
    let diags = infinite_loop_diags(src, "Param");
    assert!(
        diags.iter().any(|(_, s, _)| *s == Severity::Error),
        "Param: {diags:?}"
    );
}

/// The negative: the closures the array holds write a constant.
#[test]
fn an_array_of_settling_closures_feeds_nothing() {
    let src = r#"
import { useState, useEffect } from 'react';
export function App() {
  const [n, setN] = useState(0);
  const fs = [() => setN(0)];
  useEffect(() => { fs.forEach((f) => f()); });
  return <div>{n}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "App");
    assert!(diags.is_empty(), "{diags:?}");
}

// ── #258: a name a nested body assigns is shared by every body that binds it ─

/// `step` is 1 once a closure has assigned it: called by name, run by a sync
/// array method, handed to a callee the analysis does not see, or an effect
/// assigning the render's variable before the next effect reads it. Every
/// form loops in React; `setN(n + step)` was read as the bail-out `setN(n)`.
#[test]
fn a_name_a_closure_assigns_feeds_the_loop() {
    let src = r#"
import { useState, useEffect } from 'react';
import { runNow } from 'ext';
export function Called() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let step = 0;
    const arm = () => { step = 1; };
    arm();
    setN(n + step);
  });
  return <div>{n}</div>;
}
export function SyncCallback() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let step = 0;
    [1].forEach(() => { step = 1; });
    setN(n + step);
  });
  return <div>{n}</div>;
}
export function Escaped() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let step = 0;
    runNow(() => { step = 1; });
    setN(n + step);
  });
  return <div>{n}</div>;
}
export function OtherEffect() {
  const [n, setN] = useState(0);
  let step = 0;
  useEffect(() => { step = 1; });
  useEffect(() => { setN(n + step); });
  return <div>{n}</div>;
}
"#;
    for c in ["Called", "SyncCallback", "Escaped", "OtherEffect"] {
        let diags = infinite_loop_diags(src, c);
        assert!(
            diags.iter().any(|(_, s, _)| *s == Severity::Warning)
                && !diags.iter().any(|(_, s, _)| *s == Severity::Error),
            "{c}: {diags:?}"
        );
    }
}

/// The negative: the closure assigns the value the name already holds.
#[test]
fn a_closure_assigning_the_held_value_feeds_nothing() {
    let src = r#"
import { useState, useEffect } from 'react';
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let step = 0;
    const arm = () => { step = 0; };
    arm();
    setN(n + step);
  });
  return <div>{n}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "App");
    assert!(diags.is_empty(), "{diags:?}");
}

/// `o.step` is 1 after a call the analysis does not see: a closure handed to
/// it writes the member, which the allocation site keeps for the next pass,
/// or the object itself is handed to it and is opened where it escapes
/// (#258).
#[test]
fn an_object_handed_to_unseen_code_may_hold_anything_after() {
    let src = r#"
import { useState, useEffect } from 'react';
import { runNow, fill } from 'ext';
export function Closure() {
  const [n, setN] = useState(0);
  useEffect(() => {
    const o = { step: 0 };
    runNow(() => { o.step = 1; });
    setN(n + o.step);
  });
  return <div>{n}</div>;
}
export function Argument() {
  const [n, setN] = useState(0);
  useEffect(() => {
    const o = { step: 0 };
    fill(o);
    setN(n + o.step);
  });
  return <div>{n}</div>;
}
"#;
    for c in ["Closure", "Argument"] {
        let diags = infinite_loop_diags(src, c);
        assert!(
            diags.iter().any(|(_, s, _)| *s == Severity::Warning)
                && !diags.iter().any(|(_, s, _)| *s == Severity::Error),
            "{c}: {diags:?}"
        );
    }
}

/// The negative: an object nothing unseen reaches keeps its members.
#[test]
fn an_object_kept_local_keeps_its_members() {
    let src = r#"
import { useState, useEffect } from 'react';
import { runNow } from 'ext';
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    const o = { step: 0 };
    runNow(() => {});
    setN(n + o.step);
  });
  return <div>{n}</div>;
}
"#;
    let diags = infinite_loop_diags(src, "App");
    assert!(diags.is_empty(), "{diags:?}");
}

/// A handler, an effect and an escaped closure each add one to a member or a
/// shared name. The heap and the shared names are part of the fixpoint
/// carrier (#258); widened, the fixpoint still ends, and the slot the
/// effect writes the member into loops through it.
#[test]
fn a_counter_in_the_heap_or_a_shared_name_still_converges() {
    let src = r#"
import { useState, useEffect } from 'react';
import { runNow } from 'ext';
export function App() {
  const [n, setN] = useState(0);
  const box = { n: 0 };
  let count = 0;
  useEffect(() => {
    runNow(() => { count = count + 1; });
    setN(box.n + count);
  });
  return <button onClick={() => { box.n = box.n + 1; }}>{n}</button>;
}
"#;
    let result = parse_and_analyze(src);
    let app = &result.components[&result.component_named("App").unwrap()];
    assert!(app.iterations < 100, "{} iterations", app.iterations);
    let diags = infinite_loop_diags(src, "App");
    assert!(
        diags.iter().any(|(_, s, _)| *s == Severity::Warning),
        "{diags:?}"
    );
}

/// C1's no-deps effect re-triggers itself through a closure an unknown
/// callee runs. C1 also renders C0, whose cleanup writes App's slot, so the
/// self-edge shares one strongly connected component with the cycle through
/// C0's effect: each effect carrying an edge inside it is on a loop, and
/// reports one (#263).
#[test]
fn every_effect_with_an_edge_in_a_cyclic_component_reports_a_cycle() {
    let src = r#"
import { useState, useEffect } from 'react';
import { runNow } from 'ext';
export function C0({ on1 }) {
  useEffect(() => {
    return () => { on1(0); };
  });
  return <div />;
}
export function C1() {
  const [s0, setS0] = useState(2);
  useEffect(() => {
    runNow(() => setS0((prev) => prev + 2));
  });
  return <div>{0 && <C0 />}</div>;
}
export function App() {
  const [s0, setS0] = useState(2);
  return <div><C0 on1={setS0} /><C1 /></div>;
}
"#;
    let diags = infinite_loop_diags(src, "C1");
    assert!(
        !diags.is_empty() && diags.iter().all(|(_, s, _)| *s == Severity::Warning),
        "{diags:?}"
    );
}

/// The write sits three callbacks deep — a closure an unknown callee runs,
/// `forEach`'s callback, the array entry its parameter is bound to (#253).
/// The fixpoint inlines that deep, so the writer relation must too (#266);
/// the constant twin stores the value already there and stays silent.
#[test]
fn a_write_three_callbacks_deep_closes_the_effect_loop() {
    let src = |write: &str| {
        format!(
            r#"
import {{ useState, useEffect }} from 'react';
import {{ runNow }} from 'ext';
export function App() {{
  const [n, setN] = useState(0);
  useEffect(() => {{
    runNow(() => [() => setN({write})].forEach((f) => f()));
  }}, [n]);
  return <div>{{n}}</div>;
}}
"#
        )
    };
    let grows = infinite_loop_diags(&src("n + 1"), "App");
    assert!(
        !grows.is_empty() && grows.iter().all(|(_, s, _)| *s == Severity::Warning),
        "{grows:?}"
    );
    assert!(infinite_loop_diags(&src("1"), "App").is_empty());
}

/// A closure kept in a ref — written into `current`, or only `useRef`'s
/// argument, or through a local hook that hands the ref back — is what a
/// call through `ref.current` runs: an effect calling it after every commit
/// closes the loop (#268). Called only from a click handler, it does not.
#[test]
fn a_call_through_a_ref_runs_the_closures_the_ref_holds() {
    let assigned = r#"
import { useState, useEffect, useRef } from 'react';
export function App() {
  const [n, setN] = useState(0);
  const cb = () => setN(n + 1);
  const ref = useRef(cb);
  ref.current = cb;
  useEffect(() => { ref.current(); });
  return <div>{n}</div>;
}
"#;
    let init_only = r#"
import { useState, useEffect, useRef } from 'react';
export function App() {
  const [n, setN] = useState(0);
  const ref = useRef(() => setN((c) => c + 1));
  useEffect(() => { ref.current(); });
  return <div>{n}</div>;
}
"#;
    let local_hook = r#"
import { useState, useEffect, useRef } from 'react';
function useLatest(value) {
  const ref = useRef(value);
  ref.current = value;
  return ref;
}
export function App() {
  const [n, setN] = useState(0);
  const latest = useLatest(() => setN(n + 1));
  useEffect(() => { latest.current(); });
  return <div>{n}</div>;
}
"#;
    for src in [assigned, init_only, local_hook] {
        let diags = infinite_loop_diags(src, "App");
        assert!(
            !diags.is_empty() && diags.iter().all(|(_, s, _)| *s == Severity::Warning),
            "{diags:?}"
        );
    }
    let handler = r#"
import { useState, useRef } from 'react';
export function App() {
  const [n, setN] = useState(0);
  const cb = () => setN(n + 1);
  const ref = useRef(cb);
  ref.current = cb;
  return <button onClick={() => ref.current()}>{n}</button>;
}
"#;
    assert!(infinite_loop_diags(handler, "App").is_empty());
}

/// The child of #421's programs: its effect calls the prop `on0`, which the
/// parent's elements fill with `{a}` and `{b}`.
fn joined_prop(a: &str, b: &str, call: &str) -> String {
    format!(
        r#"
import {{ useState, useEffect }} from 'react';
function C0({{ on0, p1 }}: {{ on0: (x: number) => void; p1: number }}) {{
  useEffect(() => {{ {call}; }}, [p1]);
  return null;
}}
export function App() {{
  const [s, setS] = useState(0);
  return <div><C0 on0={{{a}}} p1={{1}} /><C0 on0={{{b}}} p1={{s + 2}} /></div>;
}}
"#
    )
}

/// The change leg of the row `C0`'s effect writes `App`'s slot with.
fn carried_change(src: &str) -> Vec<reactant::engine::Change> {
    let result = parse_and_analyze(src);
    let (app, c0) = (
        result.component_named("App").unwrap(),
        result.component_named("C0").unwrap(),
    );
    result.components[&c0]
        .slot_writers
        .iter()
        .filter(|w| w.owner == Some(app))
        .map(|w| w.written.change)
        .collect()
}

#[test]
fn a_call_through_a_prop_holding_two_closures_stores_what_either_stores() {
    // #421: the writer row of `on0(p1)` stood for the first closure alone
    // (`0`, one value known in advance), and the churn graph had no edge:
    // only the cross-component arm claimed the loop React runs. It stores
    // the join of both closures' writes, and the graph closes the cycle.
    use reactant::engine::Change;
    let loops = joined_prop("() => setS(0)", "(x) => setS(x + 2)", "on0(p1)");
    assert_eq!(carried_change(&loops), vec![Change::May]);
    assert_eq!(cycles_carried_by(&loops, "C0"), 1);
    // A setter at one element and a closure at the other: the setter's `1`
    // alone is no longer the row's value.
    let mixed = joined_prop("setS", "(x) => setS(s + x)", "on0(1)");
    assert_eq!(carried_change(&mixed), vec![Change::May]);
    assert_eq!(cycles_carried_by(&mixed, "C0"), 1);
    // Both closures store the same constant: still one value known in
    // advance, which nothing moves the slot away from (React settles).
    let settles = joined_prop("() => setS(0)", "() => setS(0)", "on0(p1)");
    assert_eq!(carried_change(&settles), vec![Change::Once]);
    assert_eq!(cycles_carried_by(&settles, "C0"), 0);
}

const COMBO: &str = r#"
import { useState, useEffect } from 'react';
function Combo({ onSearchChange }: { onSearchChange: (s: string) => void }) {
  const [search, setSearch] = useState("");
  useEffect(() => { onSearchChange(search); }, [search]);
  return <input value={search} onChange={(e) => setSearch(e.target.value)} />;
}
export function App() {
  const [q, setQ] = useState("");
  return <div>{q}<Combo onSearchChange={setQ} /></div>;
}
"#;

#[test]
fn the_cross_arm_leaves_a_dep_no_parent_render_moves() {
    // dub's `Combobox` (`combobox/index.tsx:204`): the effect's one dep is
    // the child's own state, which a re-render of the parent does not move,
    // and nothing on its way up can remount it (#483).
    let diags = infinite_loop_diags(COMBO, "Combo");
    assert!(
        diags
            .iter()
            .all(|(r, _, _)| r != "cross-component-infinite-loop"),
        "{diags:?}"
    );
}

#[test]
fn the_cross_arm_states_the_condition_it_did_not_prove() {
    // The same child under a page that calls a hook the analysis does not
    // see into, which may re-render it and remount the child: the arm still
    // claims (a Warning on an unbounded parent slot), and its sentence says
    // which dep is not proven stable and why, and that a loop needs a
    // re-render of the parent to change it — no re-fire it did not prove.
    let src = format!(
        "{COMBO}{}",
        r#"
import { useThing } from "ext";
export function Page() {
  const thing = useThing();
  return <main title={thing}><App /></main>;
}
"#
    );
    let diags = infinite_loop_diags(&src, "Combo");
    let cross: Vec<_> = diags
        .iter()
        .filter(|(r, _, _)| r == "cross-component-infinite-loop")
        .collect();
    assert_eq!(cross.len(), 1, "{diags:?}");
    let (_, sev, msg) = cross[0];
    assert_eq!(*sev, Severity::Warning);
    assert!(
        msg.contains("`onSearchChange`, a state setter of parent `App`")
            && msg.contains("(`search` changes with state `search`)")
            && msg.contains("if a re-render of `App` changes one of them")
            && !msg.contains("fires again"),
        "{msg}"
    );
}

#[test]
fn a_local_helper_called_twice_is_still_one_write() {
    // The collapse of one setter call reached twice is unchanged by #421:
    // the row keeps its own value, a single constant.
    let src = r#"
import { useState, useEffect } from 'react';
export function App() {
  const [s, setS] = useState(0);
  const reset = () => setS(0);
  useEffect(() => { reset(); reset(); }, [s]);
  return <div>{s}</div>;
}
"#;
    let result = parse_and_analyze(src);
    let app = result.component_named("App").unwrap();
    let changes: Vec<_> = result.components[&app]
        .slot_writers
        .iter()
        .map(|w| w.written.change)
        .collect();
    assert!(
        !changes.is_empty() && changes.iter().all(|c| *c == reactant::engine::Change::Once),
        "{changes:?}"
    );
}

/// A child a click renders, which a second click hands another object
/// (#572): its effect reads the member that object holds, and writes after
/// every render. The child writes the slot its own prop reads, so the parent
/// gives it a new input once it is analysed: the same value, pointing where
/// no object of the heap is.
#[test]
fn a_child_rendered_after_an_event_reads_the_object_a_later_event_stores() {
    let loops = |tested: u32| {
        let src = format!(
            r#"
import {{ useState, useEffect }} from 'react';
export function App() {{
  const [view, setView] = useState({{ mode: 1 }});
  const [open, setOpen] = useState(0);
  return <div>{{open ? <Detail view={{view}} setView={{setView}} /> : null}}<button onClick={{() => setOpen(1)}} /></div>;
}}
function Detail({{ view, setView }}) {{
  const [n, setN] = useState(0);
  useEffect(() => {{ const m = view.mode; if (m === {tested}) setN((c) => c + 1); }});
  return <button onClick={{() => setView({{ mode: 2 }})}}>{{n}}</button>;
}}
"#
        );
        infinite_loop_diags(&src, "Detail").len()
    };
    assert_eq!(loops(1), 1, "the object the slot is seeded with");
    assert_eq!(loops(2), 1, "the object the second click stores");
}
