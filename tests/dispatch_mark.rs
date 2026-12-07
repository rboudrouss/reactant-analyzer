//! #439: a row is dropped as a listener's write only when a dispatch row
//! would hold it. What a literal handed to code the analysis does not follow
//! holds is ⊤ on its own: a dispatching call anywhere in the program leaves
//! its hand-over row as it is.

use std::process::Command;

/// The Warning and Error rows (`rule:line`) of the program made of `files`.
fn rows(name: &str, files: &[(&str, &str)]) -> Vec<String> {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("reactant-mark-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (file, src) in files {
        std::fs::write(dir.join(file), src).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_reactant"))
        .arg(&dir)
        .args([
            "--config",
            "tests/fixtures/all-rules.json",
            "--format",
            "json",
            "--fail-on",
            "never",
            "--warn-unfollowed-hand-overs",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run reactant binary");
    std::fs::remove_dir_all(&dir).ok();
    let doc: serde_json::Value =
        serde_json::from_str(&String::from_utf8_lossy(&out.stdout)).expect("JSON");
    let mut found: Vec<String> = doc["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["severity"] != "info")
        .map(|d| format!("{}:{}", d["rule"].as_str().unwrap(), d["line"]))
        .collect();
    found.sort();
    found
}

const APP: &str = r#"
import { useState } from "react";
function Loud(p: any) { p.onCheckedChange(Math.random()); return null; }
function pick(): any { return Loud; }
function Switch(props: any) { const C = pick(); return <C {...props} />; }
function Form({ children }: { children: (m: number) => any }) { return <form>{children(1)}</form>; }
function Inner({ setChoose }: { setChoose: (v: number) => void }) {
  return <Form>{() => <Switch onCheckedChange={setChoose} />}</Form>;
}
export function App() {
  const [c, setC] = useState(0);
  return <><Inner setChoose={(v) => setC(v)} />{c}</>;
}
"#;

const POKE: &str = "export function poke(el: HTMLElement) {\n  el.click();\n}\n";

#[test]
fn an_unused_dispatch_leaves_a_hand_over_row_as_it_is() {
    let alone = rows("alone", &[("App.tsx", APP)]);
    assert!(claims_the_setter(&alone), "{alone:?}");
    assert_eq!(rows("poke", &[("App.tsx", APP), ("zz.ts", POKE)]), alone);
}

/// `App`'s setter, handed down, is claimed where it is handed over.
fn claims_the_setter(rows: &[String]) -> bool {
    rows.iter()
        .any(|r| r.starts_with("cross-setter-in-render:"))
}

#[test]
fn a_walked_dispatch_leaves_what_a_literal_holds_as_it_is() {
    // The program's dispatch is an effect's, walked: it reaches no listener
    // that holds the closure the `children` literal carries.
    let app = APP
        .replace(
            "import { useState } from \"react\";",
            "import { useEffect, useRef, useState } from \"react\";",
        )
        .replace(
            "  const [c, setC] = useState(0);\n",
            "  const [c, setC] = useState(0);\n  const r = useRef<HTMLButtonElement>(null);\n  useEffect(() => { r.current?.focus(); }, []);\n",
        )
        .replace("return <><Inner", "return <><button ref={r} /><Inner");
    assert!(claims_the_setter(&rows("walked", &[("App.tsx", &app)])));
}

#[test]
fn a_write_a_dispatch_row_holds_is_one_row() {
    let src = r#"
import { useEffect, useRef, useState } from "react";
function Btn({ onPress }: { onPress: () => void }) {
  const r = useRef<HTMLButtonElement>(null);
  useEffect(() => { r.current?.click(); });
  return <button ref={r} onClick={onPress} />;
}
export function App() {
  const [c, setC] = useState(0);
  return <><Btn onPress={() => setC(c + 1)} />{c}</>;
}
"#;
    assert_eq!(
        rows("claimed", &[("App.tsx", src)]),
        ["cross-component-infinite-loop:5"]
    );
}
