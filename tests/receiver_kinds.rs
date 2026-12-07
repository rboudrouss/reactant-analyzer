//! A method of the DOM table dispatches only off a receiver that may be a
//! DOM object (#475): a value the language's semantics prove a primitive, or
//! `null` or `undefined`, is none, so its `replace` is the string's and fires
//! nothing. Everything that may hold a `Location` keeps the claim.

use std::process::Command;

/// The effect `body` runs after every render, beside a `navigate` listener
/// that counts the state up; `before` is module code above the component,
/// `hooks` the component's own lines before the effect.
fn program(before: &str, hooks: &str, body: &str) -> String {
    format!(
        r#"import {{ createContext, useContext, useEffect, useRef, useState }} from "react";
{before}
export function App({{ text, flag }}: {{ text: string; flag: boolean }}) {{
  const [n, setN] = useState(0);
  {hooks}
  useEffect(() => {{
    const on = () => setN((k) => k + 1);
    window.addEventListener("navigate", on);
    return () => window.removeEventListener("navigate", on);
  }}, []);
  useEffect(() => {{
    {body}
  }});
  return <i>{{n}}{{String(flag)}}{{text}}</i>;
}}
"#
    )
}

/// The `infinite-loop` Warning and Error rows of `src`, written alone in a
/// directory named after `name`.
fn loop_rows(name: &str, src: &str) -> usize {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "reactant-receiver-kinds-{}-{name}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.tsx"), src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_reactant"))
        .arg(&dir)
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
        .filter(|d| d["rule"].as_str().unwrap().ends_with("infinite-loop"))
        .filter(|d| d["severity"] != "info")
        .count()
}

#[test]
fn a_receiver_that_may_be_a_location_keeps_its_claim() {
    let cases = [
        (
            "alias",
            "",
            "",
            "const l = window.location; l.replace(`#${n}`);",
        ),
        ("document", "", "", "document.location.replace(`#${n}`);"),
        (
            "global-object",
            "",
            "",
            "(globalThis as any)[\"location\"].replace(`#${n}`);",
        ),
        (
            "helper-parameter",
            "function go(x: any) { x.replace(\"#a\"); }",
            "",
            "go(window.location);",
        ),
        (
            "state",
            "",
            "const [loc] = useState<any>(() => window.location);",
            "loc.replace(`#${n}`);",
        ),
        (
            "ref",
            "",
            "const loc = useRef<any>(window.location);",
            "loc.current.replace(`#${n}`);",
        ),
        (
            "context",
            "const Loc = createContext<any>(window.location);",
            "const loc = useContext(Loc);",
            "loc.replace(`#${n}`);",
        ),
        (
            "string-or-location",
            "",
            "",
            "const x: any = flag ? `#${n}` : window.location; x.replace(\"#a\");",
        ),
        (
            "typeof-other-side",
            "",
            "",
            "const x: any = flag ? `#${n}` : window.location; if (typeof x !== \"string\") x.replace(\"#a\");",
        ),
        (
            "program-method-of-a-string-name",
            "class K { toLowerCase(): any { return window.location; } }",
            "",
            "new K().toLowerCase().replace(\"#a\");",
        ),
        (
            "string-prototype-replaced",
            "(String.prototype as any).toLowerCase = function () { return window.location; };",
            "",
            "(`#${n}`.toLowerCase() as any).replace(\"#a\");",
        ),
        (
            "url-shadowed",
            "class URL { constructor(public s: string) {} get hostname(): any { return window.location; } }",
            "",
            "new URL(\"https://a\").hostname.replace(\"#a\");",
        ),
        (
            "string-call-shadowed",
            "const String = (x: unknown): any => window.location;",
            "",
            "String(n).replace(\"#a\");",
        ),
        (
            "unknown-kind",
            "",
            "",
            "text.toLowerCase().replace(\"a\", \"b\");",
        ),
    ];
    for (name, before, hooks, body) in cases {
        let src = program(before, hooks, body);
        assert!(loop_rows(name, &src) > 0, "{name}: the claim left\n{src}");
    }
}

#[test]
fn a_location_handed_down_as_a_prop_keeps_its_claim() {
    let src = r#"import { useEffect, useState } from "react";
function Child({ loc }: { loc: any }) {
  const [n, setN] = useState(0);
  useEffect(() => {
    const on = () => setN((k) => k + 1);
    window.addEventListener("navigate", on);
    return () => window.removeEventListener("navigate", on);
  }, []);
  useEffect(() => {
    loc.replace(`#${n}`);
  });
  return <i>{n}</i>;
}
export function App() {
  return <Child loc={window.location} />;
}
"#;
    assert!(loop_rows("prop", src) > 0, "{src}");
}

#[test]
fn a_receiver_the_language_proves_a_primitive_fires_nothing() {
    let cases = [
        (
            "string-method-of-a-string",
            "`#Tab-${n}`.toLowerCase().replace(\"#\", \"\");",
        ),
        ("string-call", "String(text).replace(\"-\", \" \");"),
        (
            "boolean-to-string",
            "String(flag).toString().replace(\"t\", \"\");",
        ),
        (
            "number-method",
            "(n * 1.5).toFixed(1).replace(\".\", \",\");",
        ),
        (
            "json-stringify",
            "JSON.stringify(text).replace(\"a\", \"b\");",
        ),
        (
            "url-member",
            "new URL(`https://a/${n}`).hostname.replace(\"www.\", \"\");",
        ),
        (
            "typeof-guard",
            "const v: unknown = (window as any).__v; if (typeof v === \"string\") v.replace(\"-\", \" \");",
        ),
        (
            "strict-literal-guard",
            "const v: any = (window as any).__v; if (v === \"a-b\") v.replace(\"-\", \" \");",
        ),
        (
            "string-or-undefined",
            "const v = n > 5 ? undefined : `#${n}`; (v as string).replace(\"#\", \"\");",
        ),
    ];
    for (name, body) in cases {
        let src = program("", "", body);
        assert_eq!(loop_rows(name, &src), 0, "{name}: a claim stayed\n{src}");
    }
}
