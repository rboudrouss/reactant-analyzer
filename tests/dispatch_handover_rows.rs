//! A dispatching call that sits in code handed to a callee the analysis does
//! not follow states the same ignorance as a setter hand-over (#507): it is an
//! Info by default, a Warning for program code under
//! `--warn-unfollowed-hand-overs`, an Info for a package's code in both
//! readings, and is counted with the hand-overs. A dispatch the render itself
//! makes, and a loop claimed through a handed callee, keep their level.

use std::process::Command;

const WARN: &str = "--warn-unfollowed-hand-overs";

fn run(extra: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_reactant"))
        .arg("tests/fixtures/dispatch_handover")
        .args([
            "--config",
            "tests/fixtures/all-rules.json",
            "--fail-on",
            "never",
        ])
        .args(extra)
        .env("NO_COLOR", "1")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run reactant binary");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn json(extra: &[&str]) -> serde_json::Value {
    let mut args = vec!["--format", "json"];
    args.extend_from_slice(extra);
    serde_json::from_str(&run(&args)).expect("JSON")
}

/// `(severity, message)` of the rows of `rule` of `component`, with `--info`.
fn rows_of(doc: &serde_json::Value, component: &str, rule: &str) -> Vec<(String, String)> {
    doc["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["component"] == component && d["rule"] == rule)
        .map(|d| {
            (
                d["severity"].as_str().unwrap().to_string(),
                d["message"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn one(doc: &serde_json::Value, component: &str, rule: &str) -> (String, String) {
    let mut rows = rows_of(doc, component, rule);
    assert_eq!(rows.len(), 1, "{component}: {rows:?}");
    rows.pop().unwrap()
}

#[test]
fn a_dispatch_in_program_code_the_analysis_does_not_follow_is_an_info_by_default() {
    let doc = json(&["--info"]);
    let (level, message) = one(&doc, "ToProgram", "setter-in-render");
    assert_eq!(level, "info", "{message}");
    assert!(
        message.contains("sits in code handed to code of the program the analysis does not follow"),
        "{message}"
    );
    assert!(!message.contains("no timing summary"), "{message}");
}

#[test]
fn the_option_brings_it_back_as_a_warning_with_the_former_message() {
    let doc = json(&["--info", WARN]);
    let (level, message) = one(&doc, "ToProgram", "setter-in-render");
    assert_eq!(level, "warning", "{message}");
    assert!(
        message.contains("sits in code handed to a callee with no timing summary"),
        "{message}"
    );
}

#[test]
fn a_dispatch_in_package_code_is_an_info_in_both_readings() {
    for extra in [&["--info"][..], &["--info", WARN][..]] {
        let doc = json(extra);
        let (level, message) = one(&doc, "ToPackage", "setter-in-render");
        assert_eq!(level, "info", "{extra:?}: {message}");
        assert!(
            message.contains("sits in code handed to package code the analysis does not see"),
            "{message}"
        );
    }
}

#[test]
fn a_dispatch_the_render_makes_and_a_loop_through_a_handed_callee_keep_their_level() {
    for extra in [&["--info"][..], &["--info", WARN][..]] {
        let doc = json(extra);
        let (level, message) = one(&doc, "InRender", "setter-in-render");
        assert_eq!(level, "warning", "{message}");
        assert!(message.contains("fires events during render"), "{message}");
        let (level, message) = one(&doc, "InEffect", "infinite-loop");
        assert_eq!(level, "warning", "{message}");
    }
}

#[test]
fn the_default_output_counts_the_dispatch_rows_it_hides_with_the_hand_overs() {
    let shown = json(&[]);
    assert_eq!(shown["summary"]["warnings"], 2, "{shown}");
    assert_eq!(shown["summary"]["hidden_infos"], 2, "{shown}");
    assert_eq!(shown["summary"]["hidden_hand_overs"], 2, "{shown}");
    assert_eq!(shown["summary"]["hidden_hand_over_setters"], 2, "{shown}");
    assert_eq!(shown["summary"]["hidden_package_hand_overs"], 1, "{shown}");
    assert_eq!(
        shown["summary"]["hidden_package_hand_over_setters"], 1,
        "{shown}"
    );
    let human = run(&[]);
    assert!(
        human.contains(
            "2 setter(s) reached by code the analysis does not follow (2 site(s), 1 of them in \
             package code) are not shown, rerun with --info to list them"
        ),
        "{human}"
    );

    let warned = json(&[WARN]);
    assert_eq!(warned["summary"]["warnings"], 3, "{warned}");
    assert_eq!(warned["summary"]["hidden_hand_overs"], 1, "{warned}");
    assert_eq!(
        warned["summary"]["hidden_package_hand_overs"], 1,
        "{warned}"
    );
}

/// A dispatching call of a hook two components use is one row of the call, at
/// the call, listing the setters of both: it counts as one site per row shown
/// and the setters it lists, as the rows `--info` prints say.
#[test]
fn the_dispatch_rows_of_one_call_in_two_components_count_as_the_rows_they_are_shown_as() {
    let dir = "tests/fixtures/dispatch_handover_shared";
    let run_in = |extra: &[&str]| -> serde_json::Value {
        let out = Command::new(env!("CARGO_BIN_EXE_reactant"))
            .arg(dir)
            .args([
                "--config",
                "tests/fixtures/all-rules.json",
                "--fail-on",
                "never",
                "--format",
                "json",
            ])
            .args(extra)
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .expect("run reactant binary");
        serde_json::from_slice(&out.stdout).expect("JSON")
    };
    let all = run_in(&["--info"]);
    let rows = all["diagnostics"].as_array().unwrap();
    let listed: usize = rows
        .iter()
        .map(|d| d["setters"].as_array().unwrap().len())
        .sum();
    assert!(rows.iter().all(|d| d["severity"] == "info"), "{all}");
    assert_eq!((rows.len(), listed), (2, 4), "{all}");

    let shown = run_in(&[]);
    assert_eq!(shown["summary"]["hidden_hand_overs"], 2, "{shown}");
    assert_eq!(shown["summary"]["hidden_hand_over_setters"], 4, "{shown}");
}
