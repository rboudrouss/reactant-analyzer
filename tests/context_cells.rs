//! A context only the program reads and provides (#28): every use of the
//! binding `createContext` made is React's — `useContext`'s argument, an
//! element's type, a `displayName` write — and every provider element of it
//! is one an analysis evaluates. A read is then the join of the default and
//! of every provider's `value`, and a provider hands its value to no code.
//! Anything else keeps the reading before: the read is ⊤, the provider's
//! value is handed over.
use std::path::PathBuf;
use std::sync::Arc;

use reactant::engine::{Config, RootStrategy};
use reactant::resolver::{
    DefaultImportResolver, LoweredProgram, MemFileSystem, analyze_lowered, lower_files_with,
};
use reactant::rules::{RuleConfig, RuleCtx, Severity, all_rules};

fn lower(files: &[(&str, &str)]) -> LoweredProgram {
    let mem =
        || MemFileSystem::from_map(files.iter().map(|(p, s)| (PathBuf::from(p), s.to_string())));
    let fs = mem();
    let resolver = DefaultImportResolver::new(Arc::new(mem()));
    let paths: Vec<PathBuf> = files.iter().map(|(p, _)| PathBuf::from(p)).collect();
    lower_files_with(&fs, &paths, &resolver)
}

/// The names of the closed contexts.
fn closed(files: &[(&str, &str)]) -> Vec<String> {
    let mut out: Vec<String> = lower(files)
        .contexts
        .ids()
        .map(|id| id.origin_name.clone())
        .collect();
    out.sort();
    out
}

/// `rule message` of every Warning or Error of the loop rules on
/// `component`, with `warnUnfollowedHandOvers` on: a hand-over to program code
/// is a Warning, the claim these tests look for.
fn claims(files: &[(&str, &str)], component: &str) -> Vec<String> {
    let r = analyze_lowered(lower(files), RootStrategy::Heuristic, Config::default());
    let ctx = RuleCtx::with_config(
        &r,
        r.component_named(component).unwrap(),
        RuleConfig::default().with_warn_unfollowed_hand_overs(true),
    );
    all_rules()
        .iter()
        .filter(|rule| {
            [
                "infinite-loop",
                "cross-component-infinite-loop",
                "setter-in-render",
                "cross-setter-in-render",
            ]
            .contains(&rule.name())
        })
        .flat_map(|rule| rule.check(&ctx))
        .filter(|d| d.severity() != Severity::Info)
        .map(|d| format!("{} {}", d.rule, d.message))
        .collect()
}

const PROVIDER: &str = r#"
import { createContext, useState } from "react";
export const Ctx = createContext<any>(null);
Ctx.displayName = "Ctx";
export function Provider({ children }: { children: any }) {
  const [n, setN] = useState(0);
  return <Ctx.Provider value={{ setN }}><p>{n}</p>{children}</Ctx.Provider>;
}
"#;

fn with_consumer(consumer: &str) -> Vec<(&'static str, String)> {
    vec![
        ("/p/ctx.tsx", PROVIDER.to_string()),
        ("/p/consumer.tsx", consumer.to_string()),
    ]
}

fn files<'a>(v: &'a [(&'static str, String)]) -> Vec<(&'static str, &'a str)> {
    v.iter().map(|(p, s)| (*p, s.as_str())).collect()
}

#[test]
fn a_context_used_only_through_react_is_closed() {
    let v = with_consumer(
        r#"
import { useContext } from "react";
import { Ctx } from "./ctx";
export function Consumer() {
  const c = useContext(Ctx);
  return <button onClick={() => c.setN(1)} />;
}
"#,
    );
    assert_eq!(closed(&files(&v)), ["Ctx"]);
}

/// Each use below may let code the analysis does not run read or provide
/// the context.
#[test]
fn any_other_use_opens_it() {
    let uses = [
        // Handed to a function as a value.
        "function useFrom(c: any) { return useContext(c); }\nexport function C() { useFrom(Ctx); return null; }",
        // React's `use`, which the cell does not model.
        "export function C() { use(Ctx); return null; }",
        // A consumer element, which calls its child with the value.
        "export function C() { return <Ctx.Consumer>{(v: any) => null}</Ctx.Consumer>; }",
        // A `useContext` call no hook entry stands for.
        "export function C() { const f = () => useContext(Ctx); return <p onClick={f} />; }",
        // Another write.
        "export function C() { (Ctx as any).Provider = null; return null; }",
    ];
    for body in uses {
        let consumer = format!(
            "import {{ use, useContext }} from \"react\";\nimport {{ Ctx }} from \"./ctx\";\n{body}\n"
        );
        let v = with_consumer(&consumer);
        assert!(closed(&files(&v)).is_empty(), "{body}");
    }
}

/// A barrel names the cell of the file that declares the context (#30).
#[test]
fn a_barrel_names_the_same_context() {
    let v = vec![
        ("/p/ctx.tsx", PROVIDER.to_string()),
        (
            "/p/index.ts",
            "export { Ctx } from \"./ctx\";\n".to_string(),
        ),
        (
            "/p/consumer.tsx",
            r#"
import { useContext } from "react";
import { Ctx } from "./index";
export function Consumer() {
  const { setN } = useContext(Ctx);
  setN(Math.random());
  return null;
}
"#
            .to_string(),
        ),
    ];
    assert_eq!(closed(&files(&v)), ["Ctx"]);
    assert!(
        claims(&files(&v), "Consumer")
            .iter()
            .any(|c| c.starts_with("cross-setter-in-render")),
        "{:?}",
        claims(&files(&v), "Consumer")
    );
}

/// The consumer claims the setter it calls while it renders; the provider
/// hands its value to no code.
#[test]
fn the_consumer_claims_what_its_render_calls() {
    let v = with_consumer(
        r#"
import { useContext } from "react";
import { Ctx } from "./ctx";
export function Consumer() {
  const { setN } = useContext(Ctx);
  setN(Math.random());
  return null;
}
"#,
    );
    let consumer = claims(&files(&v), "Consumer");
    assert!(
        consumer
            .iter()
            .any(|c| c.starts_with("cross-setter-in-render")),
        "{consumer:?}"
    );
    assert_eq!(claims(&files(&v), "Provider"), Vec::<String>::new());
}

/// A provider element no component's own bodies write (a utility's,
/// inlined where it is called) is one the filling analysis does not
/// evaluate: the context stays open, and the provider's value is handed
/// over, as before.
#[test]
fn a_provider_the_cells_miss_leaves_the_context_open() {
    let v = vec![(
        "/p/app.tsx",
        r#"
import { createContext, useContext, useState } from "react";
const Ctx = createContext<any>(null);
function wrap(value: any, children: any) {
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}
function Consumer() {
  const c = useContext(Ctx);
  return <button onClick={() => c.setN(1)} />;
}
export function App() {
  const [n, setN] = useState(0);
  return wrap({ setN }, <Consumer />);
}
"#
        .to_string(),
    )];
    let app = claims(&files(&v), "App");
    assert!(
        app.iter().any(|c| c.contains("handed to a callee")),
        "{app:?}"
    );
    // By default the same hand-over is an Info that says whose code it is.
    let r = analyze_lowered(
        lower(&files(&v)),
        RootStrategy::Heuristic,
        Config::default(),
    );
    let ctx = RuleCtx::new(&r, r.component_named("App").unwrap());
    let infos: Vec<String> = all_rules()
        .iter()
        .filter(|rule| rule.name() == "setter-in-render")
        .flat_map(|rule| rule.check(&ctx))
        .filter(|d| d.severity() == Severity::Info)
        .map(|d| d.message)
        .collect();
    assert!(
        infos
            .iter()
            .any(|m| m.contains("code of the program the analysis does not follow")),
        "{infos:?}"
    );
}

/// A dep read from the context moves when a provider of it renders (#423):
/// with the slots and the props of the component that builds it. A write of
/// the consumer's own state moves neither.
#[test]
fn a_context_dep_moves_when_a_provider_renders() {
    let consumer = |write: &str| {
        format!(
            r#"
import {{ createContext, useContext, useEffect, useState }} from "react";
const Ctx = createContext({{ items: [] as number[] }});
function Provider({{ n, children }}: {{ n: number; children: any }}) {{
  return <Ctx.Provider value={{{{ items: [n] }}}}>{{children}}</Ctx.Provider>;
}}
function Consumer({{ onBump }}: {{ onBump: () => void }}) {{
  const {{ items }} = useContext(Ctx);
  const [local, setLocal] = useState<number[]>([]);
  useEffect(() => {{
    {write};
  }}, [items]);
  return <p>{{local.length}}</p>;
}}
export function App() {{
  const [n, setN] = useState(0);
  return <Provider n={{n}}><Consumer onBump={{() => setN((k) => k + 1)}} /></Provider>;
}}
"#
        )
    };
    let own = consumer("setLocal(items.map((x) => x * 2))");
    assert_eq!(
        claims(&[("/p/app.tsx", own.as_str())], "Consumer"),
        Vec::<String>::new()
    );
    let parent = consumer("onBump()");
    let rows = claims(&[("/p/app.tsx", parent.as_str())], "Consumer");
    assert!(
        rows.iter()
            .any(|c| c.starts_with("cross-component-infinite-loop")),
        "{rows:?}"
    );
}
