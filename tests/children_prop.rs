//! #440: a component element's JSX children are its `children` prop, one
//! child the value itself, several an array of them, read as any named prop.

use std::process::Command;

/// The rows (`rule:severity:line`) of the one-file program `src`, Info
/// included, analysis limits left out.
fn rows(name: &str, src: &str) -> Vec<String> {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("reactant-children-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("App.tsx"), src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_reactant"))
        .arg(&dir)
        .args([
            "--config",
            "tests/fixtures/all-rules.json",
            "--format",
            "json",
            "--fail-on",
            "never",
            "--info",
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
        .filter(|d| d["rule"] != "analysis-limit")
        .map(|d| {
            format!(
                "{}:{}:{}",
                d["rule"].as_str().unwrap(),
                d["severity"].as_str().unwrap(),
                d["line"]
            )
        })
        .collect();
    found.sort();
    found
}

/// A program whose `Form` renders `form` and whose `App` renders `element`.
fn program(form: &str, element: &str) -> String {
    format!(
        r#"import {{ useState }} from "react";
import {{ Unseen }} from "pkg-ui";
function Loud(p: any) {{ p.onCheckedChange(Math.random()); return null; }}
function Quiet(p: any) {{ return <button onClick={{() => p.onCheckedChange(1)}} />; }}
function Form(props: any) {{ return <form>{{{form}}}</form>; }}
export function App() {{
  const [c, setC] = useState(0);
  return <>{element}{{c}}</>;
}}
"#
    )
}

const CALLS: &str = "props.children(1)";

#[test]
fn a_function_child_is_the_children_prop_the_child_calls() {
    let loud = "<Form>{() => <Loud onCheckedChange={setC} />}</Form>";
    assert_eq!(
        rows("loud", &program(CALLS, loud)),
        ["cross-setter-in-render:warning:8"]
    );
    // Written as a named `children` prop: the same reading.
    let named = "<Form children={() => <Loud onCheckedChange={setC} />} />";
    assert_eq!(
        rows("named", &program(CALLS, named)),
        ["cross-setter-in-render:warning:8"]
    );
    // A package's element: the hand-over is an Info.
    let unseen = "<Form>{() => <Unseen onCheckedChange={setC} />}</Form>";
    assert_eq!(
        rows("unseen", &program(CALLS, unseen)),
        ["cross-setter-in-render:info:8"]
    );
}

#[test]
fn a_function_child_that_settles_is_not_claimed() {
    let quiet = "<Form>{() => <Quiet onCheckedChange={setC} />}</Form>";
    assert!(rows("quiet", &program(CALLS, quiet)).is_empty());
    let loud = "<Form>{() => <Loud onCheckedChange={setC} />}</Form>";
    assert!(rows("uncalled", &program("null", loud)).is_empty());
}

#[test]
fn several_children_are_an_array_of_them() {
    // Read as the same array written as a named prop: the child's input,
    // whose body calls one (#472).
    let two = "<Form>{() => null}{() => <Loud onCheckedChange={setC} />}</Form>";
    let named = "<Form children={[() => null, () => <Loud onCheckedChange={setC} />]} />";
    let calls = "props.children[1](1)";
    let found = rows("two", &program(calls, two));
    assert_eq!(found, rows("two-named", &program(calls, named)));
    assert!(found.contains(&"cross-setter-in-render:warning:8".to_string()));
}
