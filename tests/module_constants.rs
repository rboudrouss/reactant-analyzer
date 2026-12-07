//! A module object constant gives its members (#419): a static member chain
//! off a module-scope `const` initialised by an object literal reads what the
//! literal holds, in its file and in any file importing it, through barrels,
//! unless the program can have changed it — a write rooted at the name or an
//! import of it, an object of the literal read as a value — where it reads
//! unknown, as before.

use std::process::Command;

/// The sorted `rule:severity` of every row reactant prints under `--info`
/// for `tests/fixtures/module_constants/<dir>`.
fn rows(dir: &str) -> Vec<String> {
    let out = Command::new(env!("CARGO_BIN_EXE_reactant"))
        .arg(format!("tests/fixtures/module_constants/{dir}"))
        .args([
            "--config",
            "tests/fixtures/all-rules.json",
            "--fail-on",
            "never",
            "--info",
            "--warn-unfollowed-hand-overs",
            "--format",
            "json",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run reactant binary");
    let json: serde_json::Value =
        serde_json::from_str(&String::from_utf8_lossy(&out.stdout)).expect("JSON");
    let mut rows: Vec<String> = json["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["rule"] != "widening-info")
        .map(|d| {
            format!(
                "{}:{}",
                d["rule"].as_str().unwrap(),
                d["severity"].as_str().unwrap()
            )
        })
        .collect();
    rows.sort();
    rows
}

/// The members are what the literal holds, wherever the constant is read:
/// a number a guard compares, in the constant's file, through an import and
/// through a barrel.
#[test]
fn an_unchanged_constant_reads_its_literal() {
    // `numeric_key`: a literal computed key (`spacing[2]`, `color["red"]`).
    // `shadowed`: a write through a parameter named like the constant is
    // that local's.
    for dir in ["imported", "barrel", "numeric_key", "shadowed"] {
        assert_eq!(rows(dir), Vec::<String>::new(), "{dir}");
    }
}

/// A write rooted at the constant (in another file, through a namespace
/// import, through a binding of a nested object) or the constant handed on
/// as a value: its members read unknown, the base's reading.
#[test]
fn a_constant_the_program_may_change_reads_unknown() {
    for dir in ["written", "escaped", "alias_written"] {
        assert_eq!(rows(dir), vec!["setter-in-render:warning"], "{dir}");
    }
    assert_eq!(rows("namespace_written"), vec!["setter-in-render:warning"]);
}
