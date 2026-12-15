//! A store writer spelled through the names of the component that built a
//! closure, called where another component runs it (#508): the walk reads
//! that body in the caller's names, which bind none of the builder's, so a
//! call through a name the body does not bind, which the call relation
//! resolves to nothing, is read as a write of the store (ADR-046). Run
//! through the binary: what a child is handed comes from its parent's
//! element, which the whole pipeline places.

/// The loop rows of `src`, `rule:severity`, as the binary reports them.
fn loop_rows(src: &str) -> Vec<String> {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "reactant-handed-down-{}-{}",
        std::process::id(),
        src.len() as u64 * 31 + src.bytes().map(u64::from).sum::<u64>()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.tsx"), src).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_reactant"))
        .arg(&dir)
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
        .expect("run reactant binary");
    std::fs::remove_dir_all(&dir).ok();
    let doc: serde_json::Value =
        serde_json::from_str(&String::from_utf8_lossy(&out.stdout)).expect("JSON");
    doc["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["rule"].as_str().unwrap().ends_with("infinite-loop"))
        .map(|d| {
            format!(
                "{}:{}",
                d["rule"].as_str().unwrap(),
                d["severity"].as_str().unwrap()
            )
        })
        .collect()
}

/// #508's program: each child's mount navigates through a closure `App`
/// built, which flips `on`, which mounts the other child. React loops.
#[test]
fn a_writer_in_a_closure_a_remounted_child_calls_on_mount_loops() {
    let found = loop_rows(
        r#"
        import { useEffect } from "react";
        import { useRouter, usePathname } from "next/navigation";
        function A({ flip }: any) { useEffect(() => { flip(); }, []); return <i />; }
        function B({ flip }: any) { useEffect(() => { flip(); }, []); return <b />; }
        export function App() {
          const path = usePathname();
          const r = useRouter();
          const on = path === "/on";
          const flip = () => r.push(on ? "/off" : "/on");
          return <main>{on && <A flip={flip} />}{!on && <B flip={flip} />}</main>;
        }
        "#,
    );
    assert!(!found.is_empty(), "{found:?}");
    assert!(found.iter().all(|r| r.ends_with(":warning")), "{found:?}");
}

/// A child's effect on a held value calls the parent's closure, which
/// navigates: the location moves, the effect runs again.
#[test]
fn a_writer_in_a_closure_a_child_effect_calls_loops() {
    let found = loop_rows(
        r#"
        import { useEffect } from "react";
        import { useLocation, useNavigate } from "react-router-dom";
        function Child({ loc, go }: any) {
          useEffect(() => { go(); }, [loc]);
          return null;
        }
        export function App() {
          const loc = useLocation();
          const nav = useNavigate();
          return <Child loc={loc} go={() => nav("/x/" + Math.random())} />;
        }
        "#,
    );
    assert_eq!(found, vec!["infinite-loop:warning"]);
}

/// The same closure handed to a child that runs it from a click only: a
/// user event's write, no loop.
#[test]
fn a_writer_in_a_closure_a_child_runs_on_click_stays_silent() {
    let found = loop_rows(
        r#"
        import { useLocation, useNavigate } from "react-router-dom";
        function Child({ go }: any) {
          return <button onClick={() => go()}>go</button>;
        }
        export function App() {
          const loc = useLocation();
          const nav = useNavigate();
          return <Child go={() => nav("/x/" + loc.pathname)} />;
        }
        "#,
    );
    assert!(found.is_empty(), "{found:?}");
}
