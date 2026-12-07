//! An array method's callback the pass does not run as a body of the
//! program — a closure past the inlining budget — is handed what the method
//! passes it, as any argument of a callee the analysis does not follow
//! (#433). A function of the program, by name, by import or through the prop
//! its one parent passes, is a body the pass runs on the entries (#485).

use std::process::{Command, Output};

fn reactant(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_reactant"))
        .args(args)
        .env("NO_COLOR", "1")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run reactant binary")
}

/// Every (components, rule, severity, message) of the fixture: the
/// components a row is reported through, its own first.
fn findings() -> Vec<(Vec<String>, String, String, String)> {
    let out = reactant(&[
        "tests/fixtures/unrun_callbacks",
        "--config",
        "tests/fixtures/all-rules.json",
        "--format",
        "json",
        "--fail-on",
        "never",
        "--warn-unfollowed-hand-overs",
    ]);
    let doc: serde_json::Value = serde_json::from_str(&String::from_utf8_lossy(&out.stdout))
        .expect("stdout must be valid JSON");
    doc["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .iter()
        .map(|d| {
            let s = |k: &str| d[k].as_str().unwrap_or("").to_string();
            let mut components = vec![s("component")];
            components.extend(
                d["components"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|c| c.as_str().map(str::to_string)),
            );
            (components, s("rule"), s("severity"), s("message"))
        })
        .collect()
}

fn row<'a>(
    all: &'a [(Vec<String>, String, String, String)],
    component: &str,
) -> Option<&'a (Vec<String>, String, String, String)> {
    all.iter()
        .find(|(c, r, _, _)| c.iter().any(|c| c == component) && r == "setter-in-render")
}

#[test]
fn what_an_unrun_callback_is_passed_is_handed_over() {
    let all = findings();
    let found = row(&all, "PastBudget");
    assert!(
        found.is_some_and(
            |(_, _, s, m)| s == "warning" && m.contains("setter `setN` is handed to a callee")
        ),
        "{all:#?}"
    );
}

#[test]
fn a_callback_the_pass_runs_keeps_its_placed_write() {
    let all = findings();
    for component in [
        "ForEachLocal",
        "MapModuleFunction",
        "ForEachModuleArrow",
        "SomeModuleFunction",
        "ForEachImported",
        "ForEachProp",
    ] {
        assert_eq!(
            row(&all, component).map(|(_, _, s, _)| s.as_str()),
            Some("error"),
            "{component}: {all:#?}"
        );
    }
}
