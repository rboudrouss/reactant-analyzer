//! A member call named like a builtin (`o.forEach(cb)`, `o.map(cb)`) runs
//! what its receiver holds (#452, #347): an object of the program the heap
//! places runs its own member, not the builtin; an array runs the builtin.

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
        "tests/fixtures/program_named_builtin",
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

fn setter_rows<'a>(
    all: &'a [(String, String, String, String)],
    component: &str,
) -> Vec<&'a (String, String, String, String)> {
    all.iter()
        .filter(|(c, r, _, _)| c == component && r == "setter-in-render")
        .collect()
}

#[test]
fn a_program_method_named_like_a_builtin_runs() {
    let all = findings();
    let rows = setter_rows(&all, "OwnForEach");
    assert!(
        rows.iter()
            .any(|(_, _, s, m)| s == "error" && m.contains("called directly in the render body")),
        "{all:#?}"
    );
}

#[test]
fn what_a_program_method_passes_its_callback_is_run() {
    let all = findings();
    assert!(
        !setter_rows(&all, "OwnMapHandsCallback").is_empty(),
        "{all:#?}"
    );
}

#[test]
fn a_program_method_is_no_builtin_that_runs_its_callback() {
    let all = findings();
    let rows = setter_rows(&all, "OwnForEachNeverCalls");
    assert!(
        rows.iter()
            .all(|(_, _, _, m)| !m.contains("called directly in the render body")),
        "{all:#?}"
    );
}

#[test]
fn an_array_runs_the_builtin() {
    let all = findings();
    assert!(
        setter_rows(&all, "ArrayForEach")
            .iter()
            .any(|(_, _, s, _)| s == "error"),
        "{all:#?}"
    );
}
