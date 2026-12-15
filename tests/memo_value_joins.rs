//! A name is a memo's value only when every path binds it to the memo
//! (#444). `m ?? { v: 0 }` lowers to two bindings of one temporary, the memo
//! on one path and a new object on the other: the join, which the value
//! domain reads, never the memo's own value. A first-wins alias table read
//! it as the memo, held while the memo's deps hold, and an effect over it
//! was gated: a loop React runs was silent.

use std::process::{Command, Output};

fn reactant(dir: &std::path::Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_reactant"))
        .arg(dir)
        .args([
            "--config",
            "tests/fixtures/all-rules.json",
            "--format",
            "json",
            "--fail-on",
            "never",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run reactant binary")
}

/// The `infinite-loop` severity of `App`, whose render binds `or2` with
/// `bind` before an effect over `[or2]` that steps a slot.
fn loop_level(bind: &str) -> Option<String> {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "reactant-memo-join-{}-{}",
        std::process::id(),
        bind.len() as u64 * 31 + bind.bytes().map(u64::from).sum::<u64>()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let src = format!(
        "import {{ useCallback, useEffect, useMemo, useRef, useState }} from 'react';\n\
         export function App(props: {{ x?: object }}) {{\n\
           const [s0, setS0] = useState(0);\n\
           const r = useRef(null);\n\
           {bind}\n\
           useEffect(() => {{ setS0((prev) => prev + 1); }}, [or2]);\n\
           return <div>{{s0}}</div>;\n\
         }}\n"
    );
    std::fs::write(dir.join("a.tsx"), src).unwrap();
    let out = reactant(&dir);
    std::fs::remove_dir_all(&dir).ok();
    let doc: serde_json::Value =
        serde_json::from_str(&String::from_utf8_lossy(&out.stdout)).expect("JSON");
    doc["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["rule"] == "infinite-loop")
        .map(|d| d["severity"].as_str().unwrap().to_string())
}

#[test]
fn a_nullish_memo_with_a_fresh_fallback_is_fresh() {
    for bind in [
        "const m1 = useMemo(() => null, []); const or2 = m1 ?? { v: 0 };",
        "const m1 = useMemo(() => null, []); const or2 = m1 || { v: 0 };",
        "const m1 = useMemo(() => null, []); const or2 = (0 ? m1 : null) ?? { v: 0 };",
        "const m1 = useMemo(() => null, []); const or2 = 0 ? m1 : { v: 0 };",
    ] {
        assert_eq!(loop_level(bind).as_deref(), Some("error"), "{bind}");
    }
}

#[test]
fn a_memo_that_may_be_nullish_with_a_fresh_fallback_may_be_fresh() {
    for bind in [
        "const m1 = useMemo(() => props.x, [props.x]); const or2 = m1 ?? { v: 0 };",
        "const m1 = useMemo(() => null, []); const or2 = props.x ? m1 : { v: 0 };",
    ] {
        assert_eq!(loop_level(bind).as_deref(), Some("warning"), "{bind}");
    }
}

/// A memo, a callback or a ref object is never nullish: the fallback never
/// runs, and the name holds the held reference.
#[test]
fn a_held_reference_that_is_never_nullish_keeps_its_value() {
    for bind in [
        "const m1 = useMemo(() => ({}), []); const or2 = m1 ?? { v: 0 };",
        "const m1 = useCallback(() => null, []); const or2 = m1 ?? { v: 0 };",
        "const or2 = r ?? { v: 0 };",
        "const m1 = useMemo(() => ({}), []); const or2 = m1;",
    ] {
        assert_eq!(loop_level(bind), None, "{bind}");
    }
}
