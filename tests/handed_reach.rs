//! What code handed a value may run (#453): the closures it can read from the
//! value, through members, and what each returns (#425) — never a closure one
//! of them merely creates or captures, which runs only where it flows. A
//! child component an element built past the inlining budget instantiates is
//! still analysed (#460).

use std::process::Command;

/// `(rule, component)` of every setter row reactant prints, `--info`, for
/// `tests/fixtures/handed_reach/<dir>`, sorted.
fn setter_rows(dir: &str) -> Vec<(String, String)> {
    let out = Command::new(env!("CARGO_BIN_EXE_reactant"))
        .arg(format!("tests/fixtures/handed_reach/{dir}"))
        .args([
            "--config",
            "tests/fixtures/all-rules.json",
            "--fail-on",
            "never",
            "--info",
            "--format",
            "json",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run reactant binary");
    let json: serde_json::Value =
        serde_json::from_str(&String::from_utf8_lossy(&out.stdout)).expect("JSON");
    let mut rows: Vec<(String, String)> = json["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["rule"].as_str().unwrap().contains("setter-in-render"))
        .flat_map(|d| {
            let rule = d["rule"].as_str().unwrap().to_string();
            d["components"]
                .as_array()
                .unwrap()
                .iter()
                .map(move |c| (rule.clone(), c.as_str().unwrap().to_string()))
                .collect::<Vec<_>>()
        })
        .collect();
    rows.sort();
    rows.dedup();
    rows
}

fn row(rule: &str, component: &str) -> (String, String) {
    (rule.to_string(), component.to_string())
}

#[test]
fn a_handler_a_listener_calls_inside_a_handed_closure_is_no_hand_over() {
    assert_eq!(setter_rows("listener"), Vec::<(String, String)>::new());
}

#[test]
fn a_handler_the_handed_closure_runs_or_hands_on_stays_handed() {
    assert_eq!(
        setter_rows("in_body"),
        vec![
            row("setter-in-render", "Direct"),
            row("setter-in-render", "Member"),
            row("setter-in-render", "UnseenChild"),
        ]
    );
}

#[test]
fn what_a_handed_closure_returns_is_handed_too() {
    assert_eq!(
        setter_rows("returned"),
        vec![
            row("setter-in-render", "ReturnsHandler"),
            row("setter-in-render", "ReturnsNewClosure"),
            row("setter-in-render", "ReturnsObject"),
            row("setter-in-render", "ReturnsSetter"),
        ]
    );
}

#[test]
fn a_child_built_past_the_inlining_budget_is_analysed() {
    assert_eq!(
        setter_rows("past_budget"),
        vec![row("cross-setter-in-render", "Loud")]
    );
}
