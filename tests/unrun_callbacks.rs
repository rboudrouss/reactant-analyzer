//! An array method's callback the pass does not run as a body of the
//! program — a module function, an import, a prop, a closure past the
//! inlining budget — is handed what the method passes it, as any argument of
//! a callee the analysis does not follow (#433): before, `[setN].map(bump)`
//! with `bump` a module function was silent at every level.

use std::process::{Command, Output};

fn reactant(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_reactant"))
        .args(args)
        .env("NO_COLOR", "1")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run reactant binary")
}

/// Every (component, rule, severity, message) of the fixture.
fn findings() -> Vec<(String, String, String, String)> {
    let out = reactant(&[
        "tests/fixtures/unrun_callbacks",
        "--config",
        "tests/fixtures/all-rules.json",
        "--format",
        "json",
        "--fail-on",
        "never",
    ]);
    let doc: serde_json::Value = serde_json::from_str(&String::from_utf8_lossy(&out.stdout))
        .expect("stdout must be valid JSON");
    doc["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .iter()
        .map(|d| {
            let s = |k: &str| d[k].as_str().unwrap_or("").to_string();
            (s("component"), s("rule"), s("severity"), s("message"))
        })
        .collect()
}

fn row<'a>(
    all: &'a [(String, String, String, String)],
    component: &str,
) -> Option<&'a (String, String, String, String)> {
    all.iter()
        .find(|(c, r, _, _)| c == component && r == "setter-in-render")
}

#[test]
fn what_an_unrun_callback_is_passed_is_handed_over() {
    let all = findings();
    for component in [
        "MapModuleFunction",
        "ForEachModuleArrow",
        "SomeModuleFunction",
        "ForEachImported",
        "ForEachProp",
        "PastBudget",
    ] {
        let found = row(&all, component);
        assert!(
            found
                .is_some_and(|(_, _, s, m)| s == "warning"
                    && m.contains("setter `setN` is handed to a callee")),
            "{component}: {all:#?}"
        );
    }
}

/// #452: a method of the program named like a builtin runs.
#[test]
fn a_program_method_named_like_a_builtin_runs() {
    let all = findings();
    assert!(row(&all, "OwnForEach").is_some(), "{all:#?}");
}

#[test]
fn a_callback_the_pass_runs_keeps_its_placed_write() {
    let all = findings();
    assert_eq!(
        row(&all, "ForEachLocal").map(|(_, _, s, _)| s.as_str()),
        Some("error"),
        "{all:#?}"
    );
}
