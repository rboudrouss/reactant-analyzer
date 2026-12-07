//! #130 and the two precision defects the wider walk exposed.
//!
//! The walk reaches a `Call` in every expression position, not only in
//! statement position — so a write nested in another call's argument, a JSX
//! prop or a ternary arm is in the writer relation. Three things had to hold
//! for that to be reportable:
//!
//! 1. the write is found at all (`setter_phase/App.tsx`);
//! 2. `setter-in-render` reads the phase the walk assigned it, so a proven
//!    deferred write is silent and a ⊤ one does not claim to be a direct call;
//! 3. a variable that is a setter only by *capture* cannot be certified
//!    (`setter_capture/App.tsx`), and a component's own setter is not a
//!    parent's just because its name was salted (`setter_identity/`).

use std::process::{Command, Output};

fn reactant(fixture: &str, extra: &[&str]) -> Output {
    let mut args = vec!["check", fixture, "--all-roots", "--fail-on", "never"];
    args.extend_from_slice(extra);
    Command::new(env!("CARGO_BIN_EXE_reactant"))
        .args(&args)
        .env("NO_COLOR", "1")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run reactant binary")
}

fn report(fixture: &str) -> String {
    String::from_utf8_lossy(&reactant(fixture, &[]).stdout).into_owned()
}

/// `report` with the Info rows, where a setter handed to a callee with no
/// timing summary is reported.
fn report_info(fixture: &str) -> String {
    String::from_utf8_lossy(&reactant(fixture, &["--info"]).stdout).into_owned()
}

const PHASE: &str = "tests/fixtures/setter_phase";
const IDENTITY: &str = "tests/fixtures/setter_identity";
const CAPTURE: &str = "tests/fixtures/setter_capture";

/// One line of the report for the named component, or `""`.
fn line_for(out: &str, component: &str) -> String {
    let mut lines = out
        .lines()
        .skip_while(|l| !l.trim_start().starts_with(component));
    lines.next();
    lines.next().unwrap_or("").to_string()
}

#[test]
fn a_setter_call_in_another_calls_argument_is_a_render_write() {
    let out = report(PHASE);
    let line = line_for(&out, "NestedArgument");
    assert!(
        line.contains("error") && line.contains("setter-in-render"),
        "`wrap(setN(1))` is a write in the render pass, and an unconditional \
         one — the walk must reach a call that is not in statement position:\n{out}"
    );
}

#[test]
fn a_setter_call_inside_a_jsx_prop_value_is_a_render_write() {
    let out = report(PHASE);
    let line = line_for(&out, "NestedInJsxProp");
    assert!(
        line.contains("error") && line.contains("setter-in-render"),
        "a prop's value is evaluated during render:\n{out}"
    );
}

#[test]
fn a_callee_with_no_timing_summary_warns_without_claiming_a_direct_call() {
    // `compose` is the program's (`./util`), a binding its module reassigns,
    // which the analysis does not follow (#464): a Warning under
    // `--warn-unfollowed-hand-overs`, which a package's callee would not be.
    let out = String::from_utf8_lossy(&reactant(PHASE, &["--warn-unfollowed-hand-overs"]).stdout)
        .into_owned();
    let line = line_for(&out, "UnknownTiming");
    assert!(
        line.contains("warn") && line.contains("no timing summary"),
        "⊤ includes the render pass, so the row stays — but `called directly \
         in the render body` states the one thing the walk could not \
         establish:\n{out}"
    );
    assert!(
        !line.contains("called directly"),
        "the certain wording belongs to a `Sync` row only:\n{out}"
    );
}

#[test]
fn a_callee_the_analysis_does_not_follow_is_an_info_by_default() {
    // The same row without the option: an Info, hidden, that says the code is
    // the program's and nothing to fix if it runs the setter on events only.
    let shown = report(PHASE);
    assert!(!shown.contains("UnknownTiming"), "{shown}");
    let out = report_info(PHASE);
    let line = line_for(&out, "UnknownTiming");
    assert!(
        line.contains("info")
            && line.contains("handed to code of the program the analysis does not follow")
            && !line.contains("no timing summary"),
        "{out}"
    );
}

#[test]
fn a_write_a_known_registrar_deferred_is_not_a_render_write() {
    let out = report(PHASE);
    assert!(
        !out.contains("DeferredWrite"),
        "`setTimeout(() => setN(1))` is proof the write is not in the render \
         pass — this rule has nothing to say about it:\n{out}"
    );
}

#[test]
fn every_site_of_a_setter_is_judged_not_only_the_first() {
    // The rule kept one site per setter, the most synchronous: a site it
    // cleared — a settling guard, a timer — hid one it must report.
    // `runNow` is a package's (`some-pkg`): the hand-over is an Info.
    let out = report_info(PHASE);
    let line = line_for(&out, "DeferredAndEscaped");
    assert!(
        line.contains("info") && line.contains("package code the analysis does not see"),
        "`runNow(() => setN(n + 1))` may run during render:\n{out}"
    );
    // A second render-pass write of the slot also voids the first's
    // settling proof: the next render reads whichever ran last.
    let line = line_for(&out, "SettledAndEscaped");
    assert!(
        line.contains("warn") && line.contains("setter-in-render"),
        "{out}"
    );
}

#[test]
fn a_guard_inside_a_sync_callback_the_render_runs_is_read_by_the_settling_proof() {
    // #269: the guard is the callback's, read where the callback runs.
    let out = report(PHASE);
    for name in ["SyncCallbackSettles", "NestedSyncCallbackSettles"] {
        assert!(!out.contains(name), "{name} settles:\n{out}");
    }
    assert!(line_for(&out, "SyncCallbackGrows").contains("setter-in-render"));
    let out = report_info(PHASE);
    let line = line_for(&out, "EscapedCallbackGuard");
    assert!(
        line.contains("info") && line.contains("package code the analysis does not see"),
        "an escaped callback's guard may read a stale value:\n{out}"
    );
}

#[test]
fn a_components_own_setter_is_not_a_parents_when_its_name_was_salted() {
    let out = report(IDENTITY);
    assert!(
        !out.contains("cross-setter-in-render"),
        "two files define `Demo`, so both are keyed `Demo@<file>` — the owner \
         recorded on the setter must use that same spelling, or a component \
         reads as its own parent:\n{out}"
    );
}

#[test]
fn a_setter_a_closure_only_carries_cannot_be_certified() {
    // What the render's call runs is the call relation's (ADR-047): the
    // closure's one write of `onPick` sits in a click handler, a write the
    // render never runs. The capture is no row of the render.
    let out = report(CAPTURE);
    assert!(
        !out.contains("cross-setter-in-render") && !out.contains("error"),
        "`renderRows` puts `onPick` inside a JSX handler and never calls it:\n{out}"
    );
}

#[test]
fn a_settling_render_write_is_not_verified_as_no_setter_call() {
    let stdout = reactant(PHASE, &["--info", "--show-clean"]).stdout;
    let out = String::from_utf8_lossy(&stdout);
    let section: Vec<&str> = out
        .lines()
        .skip_while(|l| !l.trim_start().starts_with("SettlingGuard"))
        .skip(1)
        .take_while(|l| l.starts_with("    "))
        .collect();
    assert!(
        !section
            .iter()
            .any(|l| l.contains("setter-in-render")
                && l.contains("no setter is called during render")),
        "`if (s) setS(null)` calls a setter during render; the rule drops it \
         because it settles, and may claim only that:\n{out}"
    );
    assert!(
        section.iter().any(|l| l.contains("verified")
            && l.contains("setter-in-render")
            && l.contains("fails to settle")),
        "the rule did check the component, and says what it proved:\n{out}"
    );
}

#[test]
fn a_memo_body_write_is_a_render_write_certain_only_when_the_memo_runs_every_render() {
    // #249: a memo body runs during render, each time the memo recomputes.
    let out = report(PHASE);
    let line = line_for(&out, "MemoNoDeps");
    assert!(
        line.contains("error") && line.contains("setter-in-render") && line.contains("useMemo"),
        "no deps array: the body and its unconditional write run at every render:\n{out}"
    );
    for component in ["MemoSlotDep", "MemoGuarded"] {
        let line = line_for(&out, component);
        assert!(
            line.contains("warn") && line.contains("setter-in-render"),
            "{component}: a re-run on a dep `n + 1` may not move, or a guarded write, \
             is a possible loop, never a certain one:\n{out}"
        );
    }
    for component in ["MemoMountOnly", "CallbackBody"] {
        assert!(
            !out.contains(component),
            "{component}: an empty list runs the body once per mount, and a \
             callback body does not run during render:\n{out}"
        );
    }
}

const NAMES: &str = "tests/fixtures/setter_names";

/// The `setter `…`` a component's `setter-in-render` row names.
fn named_setter(component: &str) -> String {
    let out = report(NAMES);
    let line = line_for(&out, component);
    let after = line
        .split_once("setter `")
        .unwrap_or_else(|| panic!("no setter named for {component}:\n{out}"))
        .1;
    after.split('`').next().unwrap_or("").to_string()
}

#[test]
fn a_setter_read_off_an_index_is_named_as_the_source_indexes_it() {
    assert_eq!(named_setter("IndexAccess"), "t[1]");
}

#[test]
fn a_setter_read_off_a_hook_value_keeps_its_member_path() {
    assert_eq!(named_setter("MemberOfHook"), "c.set");
}

#[test]
fn a_setter_returned_by_a_call_is_named_by_that_call() {
    assert_eq!(named_setter("CallOfHook"), "useCounter(…).set");
    assert_eq!(named_setter("CallOfUtility"), "pick(…)");
    assert_eq!(named_setter("CallOfLocalFn"), "getSetter(…)");
}

#[test]
fn the_trace_names_the_setter_as_the_message_does_and_json_keeps_the_variable() {
    let trace = String::from_utf8_lossy(&reactant(NAMES, &["--trace"]).stdout).into_owned();
    assert!(
        trace.contains("`getSetter(…)` is a state setter"),
        "the witness step names the callee by its call:\n{trace}"
    );
    let json = String::from_utf8_lossy(&reactant(NAMES, &["--format", "json"]).stdout).into_owned();
    assert!(
        json.contains("\"callee\":\"__call_") || json.contains("\"callee\": \"__call_"),
        "the machine-readable `callee` is the variable, unchanged:\n{json}"
    );
}

#[test]
fn a_call_returned_by_a_call_is_named_through_both() {
    assert_eq!(named_setter("CallOfCall"), "getGetter(…)(…)");
}
