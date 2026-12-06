//! A member call resolves to a program body, then to a member a package's
//! registry entry names off the object its hook returned, and only then to a
//! name of the DOM table (#298, #428): `router.replace()` of next's router is
//! the router's store write, `form.reset()` of react-hook-form resets the
//! form's store, and neither fires a DOM event; `window.location.replace()`
//! still navigates.

use std::process::Command;

/// Every (rule, severity, dispatching call) reactant reports for
/// `tests/fixtures/registry_callee/<dir>`.
fn rows(dir: &str) -> Vec<(String, String, Option<String>)> {
    let out = Command::new(env!("CARGO_BIN_EXE_reactant"))
        .arg(format!("tests/fixtures/registry_callee/{dir}"))
        .args([
            "--config",
            "tests/fixtures/all-rules.json",
            "--fail-on",
            "never",
            "--format",
            "json",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run reactant binary");
    let json: serde_json::Value =
        serde_json::from_str(&String::from_utf8_lossy(&out.stdout)).expect("JSON");
    json["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            (
                d["rule"].as_str().unwrap().to_string(),
                d["severity"].as_str().unwrap().to_string(),
                d["dispatch"].as_str().map(str::to_string),
            )
        })
        .collect()
}

/// next's `router.replace()` in an effect whose dep reads `router.query`:
/// the store loop main claims stays, and no listener of the program is
/// run by it.
#[test]
fn a_router_member_writes_the_store_and_fires_no_event() {
    let rows = rows("next_router");
    assert!(
        rows.iter()
            .any(|(rule, sev, d)| rule == "infinite-loop" && sev == "warning" && d.is_none()),
        "{rows:?}"
    );
    assert!(rows.iter().all(|(_, _, d)| d.is_none()), "{rows:?}");
}

/// react-hook-form's `form.reset()` is no form element's `reset()`: the
/// `onReset` handler is not run by it.
#[test]
fn a_form_library_reset_is_no_dom_reset() {
    assert_eq!(rows("rhf_reset"), Vec::new());
}

/// The window's `location.replace()` still navigates, reaching a
/// `navigate` listener.
#[test]
fn a_location_replace_still_navigates() {
    let rows = rows("location_replace");
    assert!(
        rows.iter()
            .any(|(rule, _, _)| rule.ends_with("infinite-loop")),
        "{rows:?}"
    );
}
