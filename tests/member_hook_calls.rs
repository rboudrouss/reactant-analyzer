//! A member hook call `r.useX()` resolves through its receiver's import
//! (#434): a package's binding or namespace is that package's hook, a
//! namespace of a program file that file's export, never the program hook
//! that happens to share the name. Before, `trpc.useThing()` ran the
//! program's `useThing`, which returns a constant, and a loop through the
//! package hook's result read as verified.

use std::process::{Command, Output};

fn reactant(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_reactant"))
        .args(args)
        .env("NO_COLOR", "1")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run reactant binary")
}

/// Every (component, rule, severity) of the fixture.
fn findings() -> Vec<(String, String, String)> {
    let out = reactant(&[
        "tests/fixtures/member_hook_calls",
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
            (s("component"), s("rule"), s("severity"))
        })
        .collect()
}

fn loop_level(all: &[(String, String, String)], component: &str) -> Option<String> {
    all.iter()
        .find(|(c, r, _)| c == component && r == "infinite-loop")
        .map(|(_, _, s)| s.clone())
}

#[test]
fn a_package_receiver_is_the_package_hook() {
    let all = findings();
    for component in ["PackageBinding", "PackageNamespace", "PackageChain"] {
        assert_eq!(
            loop_level(&all, component).as_deref(),
            Some("warning"),
            "{component}: {all:#?}"
        );
    }
}

#[test]
fn a_program_namespace_is_that_file_export() {
    let all = findings();
    assert!(
        loop_level(&all, "ProgramNamespaceFresh").is_some(),
        "{all:#?}"
    );
    assert_eq!(loop_level(&all, "ProgramNamespaceConst"), None, "{all:#?}");
}

#[test]
fn react_namespace_and_a_program_object_keep_their_hooks() {
    let all = findings();
    assert_eq!(
        loop_level(&all, "ReactNamespace").as_deref(),
        Some("error"),
        "{all:#?}"
    );
    assert!(loop_level(&all, "ProgramObject").is_some(), "{all:#?}");
}

/// #451: a receiver no import settles — a module object, a prop, a local,
/// one that shadows a namespace import — holds the program hook of the
/// member's name or code the analysis does not see. The call runs the one
/// and its result is joined with what the other may return: a loop through
/// it is possible.
#[test]
fn a_receiver_no_import_settles_is_the_program_hook_or_unseen_code() {
    let all = findings();
    for component in [
        "PackageInObject",
        "PropReceiver",
        "PropShadowsNamespace",
        "LocalShadowsNamespace",
    ] {
        assert_eq!(
            loop_level(&all, component).as_deref(),
            Some("warning"),
            "{component}: {all:#?}"
        );
    }
}
