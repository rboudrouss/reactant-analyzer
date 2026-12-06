//! An element's `click()`, `focus()`, `blur()` and `requestSubmit()` fire its
//! listeners before they return, as `dispatchEvent` does (#219): a program
//! that calls one dispatches its own events.
use reactant::engine::{ComponentRegistry, Config, HookRegistry, RootStrategy, analyze_program};
use reactant::lowering::lower_program;
use reactant::rules::{RuleCtx, Severity, all_rules};

fn loop_claims(src: &str) -> usize {
    loop_severities(src).len()
}

/// Every Warning or Error row of `infinite-loop` on `App`, as its debug
/// print (message and cycles).
fn loop_rows(src: &str) -> Vec<String> {
    use oxc_allocator::Allocator;
    use oxc_parser::{ParseOptions, Parser};
    use oxc_span::SourceType;

    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, src, SourceType::tsx())
        .with_options(ParseOptions::default())
        .parse();
    let path = std::path::Path::new("test.tsx");
    let components = lower_program(&ret.program, src, path, &mut Default::default());
    let r = analyze_program(
        ComponentRegistry::from_components(components),
        HookRegistry::new(),
        RootStrategy::AllComponents,
        &Config::default(),
    );
    let ctx = RuleCtx::new(&r, r.component_named("App").unwrap());
    all_rules()
        .iter()
        .filter(|rule| rule.name() == "infinite-loop")
        .flat_map(|rule| rule.check(&ctx))
        .filter(|d| d.severity() != Severity::Info)
        .map(|d| format!("{d:?}"))
        .collect()
}

fn loop_severities(src: &str) -> Vec<Severity> {
    use oxc_allocator::Allocator;
    use oxc_parser::{ParseOptions, Parser};
    use oxc_span::SourceType;

    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, src, SourceType::tsx())
        .with_options(ParseOptions::default())
        .parse();
    assert!(ret.diagnostics.is_empty(), "{:?}", ret.diagnostics);
    let path = std::path::Path::new("test.tsx");
    let components = lower_program(&ret.program, src, path, &mut Default::default());
    let r = analyze_program(
        ComponentRegistry::from_components(components),
        HookRegistry::new(),
        RootStrategy::AllComponents,
        &Config::default(),
    );
    let ctx = RuleCtx::new(&r, r.component_named("App").unwrap());
    all_rules()
        .iter()
        .filter(|rule| rule.name() == "infinite-loop")
        .flat_map(|rule| rule.check(&ctx))
        .map(|d| d.severity())
        .filter(|s| *s != Severity::Info)
        .collect()
}

/// The `infinite-loop` Warning and Error rows the binary reports on `src`,
/// written alone in a directory named after `name`.
fn binary_loop_claims(name: &str, src: &str) -> usize {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("reactant-dispatch-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.tsx"), src).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_reactant"))
        .arg(&dir)
        .args(["--format", "json", "--fail-on", "never"])
        .output()
        .expect("run reactant binary");
    std::fs::remove_dir_all(&dir).ok();
    let doc: serde_json::Value =
        serde_json::from_str(&String::from_utf8_lossy(&out.stdout)).expect("JSON");
    doc["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["rule"] == "infinite-loop" && d["severity"] != "info")
        .count()
}

fn with_trigger(trigger: &str) -> String {
    listening_to("click", trigger)
}

fn listening_to(event: &str, trigger: &str) -> String {
    listening_on("document", event, trigger)
}

/// An effect registering a listener of `event` on `target` and running
/// `trigger`.
fn listening_on(target: &str, event: &str, trigger: &str) -> String {
    format!(
        r#"
import {{ useEffect, useState }} from "react";
export function App() {{
  const [s, setS] = useState({{}});
  useEffect(() => {{
    const h = () => setS({{}});
    {target}.addEventListener("{event}", h);
    {trigger}
    return () => {target}.removeEventListener("{event}", h);
  }});
  return <div>{{Object.keys(s).length}}</div>;
}}
"#
    )
}

#[test]
fn an_element_method_that_fires_events_makes_a_listener_run_in_place() {
    // A click fires `click`; a submission fires `submit`.
    assert!(loop_claims(&with_trigger("document.body.click();")) > 0);
    assert!(loop_claims(&listening_to("submit", "form.requestSubmit();")) > 0);
    // A focus move fires the focus events, which a focus listener hears.
    for trigger in ["document.body.focus();", "document.body.blur();"] {
        for event in ["focus", "focusin", "blur", "focusout"] {
            assert!(
                loop_claims(&listening_to(event, trigger)) > 0,
                "{event} {trigger}"
            );
        }
    }
}

#[test]
fn a_listener_no_dispatch_of_the_program_fires_runs_only_on_events() {
    // #422: a focus move fires no `click` and no `keydown`: the listener
    // runs on a user's event only, whatever the effect re-runs.
    for trigger in ["document.body.focus();", "document.body.blur();"] {
        assert_eq!(loop_claims(&with_trigger(trigger)), 0, "{trigger}");
        assert_eq!(
            loop_claims(&listening_to("keydown", trigger)),
            0,
            "{trigger}"
        );
    }
    // A dispatched `keydown` reaches a `keydown` listener only.
    let keydown = r#"document.dispatchEvent(new KeyboardEvent("keydown"));"#;
    assert!(loop_claims(&listening_to("keydown", keydown)) > 0);
    assert_eq!(loop_claims(&listening_to("resize", keydown)), 0);
    // A dispatched event the analysis cannot name may be any.
    let unnamed = "document.dispatchEvent(ev);";
    assert!(loop_claims(&listening_to("resize", unnamed)) > 0);
}

#[test]
fn a_dom_method_that_dispatches_runs_the_listeners_of_its_own_events() {
    // #428: a `reset()`, a dialog's `close()`, an `AbortController`'s
    // `abort()`, a `location.hash` write fire their events before they
    // return; a listener of another event stays a handler. (The oracle's
    // jsdom does not run them all in a container no document holds: these
    // readings are pinned here.)
    // Each listener sits where its event is fired, or on an ancestor of it:
    // the document hears what an element fires.
    for (target, event, trigger) in [
        ("document", "reset", "form.reset();"),
        ("watcher", "close", "dialog.close();"),
        ("document", "cancel", "dialog.requestClose();"),
        ("document", "beforetoggle", "el.showPopover();"),
        ("document", "invalid", "form.checkValidity();"),
        ("document", "formdata", "form.submit();"),
        ("controller.signal", "abort", "controller.abort();"),
        ("xhr", "readystatechange", "xhr.open(\"GET\", \"/x\");"),
        ("window", "beforeprint", "print();"),
    ] {
        assert!(
            loop_claims(&listening_on(target, event, trigger)) > 0,
            "{target} {event} {trigger}"
        );
    }
    // An event fired at the window, at a signal or at a `CloseWatcher`
    // never reaches the document (#428: DOM's event path).
    for (event, trigger) in [
        ("abort", "controller.abort();"),
        ("beforeprint", "print();"),
        ("close", "dialog.close();"),
    ] {
        assert_eq!(
            loop_claims(&listening_to(event, trigger)),
            0,
            "document {event} {trigger}"
        );
    }
    // A navigation writes the URL store too, claimed as such: the listener's
    // own cycle, through state `s`, is claimed besides, a keydown
    // listener's is not.
    let claims_s = |src: &str| loop_rows(src).iter().any(|d| d.contains("`s` →"));
    for (event, trigger) in [
        ("popstate", "location.hash = \"x\";"),
        ("popstate", "window.location.assign(\"#x\");"),
        ("navigate", "history.pushState(null, \"\", \"/x\");"),
    ] {
        assert!(
            claims_s(&listening_on("window", event, trigger)),
            "{event} {trigger}"
        );
        assert!(
            !claims_s(&listening_on("window", "keydown", trigger)),
            "keydown {trigger}"
        );
        // Fired at the window or its `navigation`: no document listener
        // hears it.
        assert!(
            !claims_s(&listening_to(event, trigger)),
            "document {event} {trigger}"
        );
    }
    for (event, trigger) in [
        ("keydown", "form.reset();"),
        ("keydown", "dialog.close();"),
        ("keydown", "controller.abort();"),
        // (`history.pushState` and a `location` write are also store writes,
        // claimed as such: no neighbour of theirs here.)
        ("select", "input.select();"),
        ("play", "video.play();"),
    ] {
        assert_eq!(
            loop_claims(&listening_to(event, trigger)),
            0,
            "{event} {trigger}"
        );
    }
}

#[test]
fn a_method_of_a_primitive_or_a_language_namespace_dispatches_nothing() {
    // #428: a DOM method's name on a string or on `Object` is the
    // language's method. As spelled, no body of the program fires its
    // events, so a listener of them stays a handler.
    for trigger in [
        "\"/a\".replace(\"a\", \"b\");",
        "`/${s}`.replace(\"a\", \"b\");",
        "Object.assign({}, { a: 1 });",
    ] {
        assert_eq!(
            loop_claims(&listening_on("window", "popstate", trigger)),
            0,
            "{trigger}"
        );
    }
    // Unless a file writes into the prototype the method comes from (read
    // off the files, as the binary does).
    let literal = listening_on("window", "popstate", "\"/a\".replace(\"a\", \"b\");");
    let patched = format!(
        "{literal}\n(String.prototype as any).replace = () => window.location.assign(\"#x\");\n"
    );
    assert_eq!(binary_loop_claims("literal", &literal), 0);
    assert!(binary_loop_claims("patched", &patched) > 0);
    // A value surely a string: the call runs no listener where it is.
    let child = |receiver: &str| {
        format!(
            r#"
import {{ useEffect, useState }} from "react";
function Child() {{
  const p = {receiver};
  p.replace("a", "b");
  return <i />;
}}
export function App() {{
  const [n, setN] = useState(0);
  useEffect(() => {{
    const h = () => setN((x) => x + 1);
    window.addEventListener("popstate", h);
    return () => window.removeEventListener("popstate", h);
  }}, []);
  return <div>{{n}}<Child /></div>;
}}
"#
        )
    };
    let crosses = |src: &str| {
        claims_on(src, "Child")
            .iter()
            .any(|(rule, _)| rule == "cross-setter-in-render")
    };
    assert!(crosses(&child("location")));
    assert!(!crosses(&child("\"/a\"")));
    assert!(!crosses(&child("Math.random() > 0.5 ? \"/a\" : \"/b\"")));
}

#[test]
fn a_handler_a_spread_brings_to_a_host_element_is_a_listener() {
    // #430: React calls a spread's `on*` members as it calls written ones.
    let src = |props: &str, element: &str| {
        format!(
            r#"
import {{ useEffect, useRef, useState }} from "react";
export function App() {{
  const [n, setN] = useState(0);
  const ref = useRef<HTMLButtonElement>(null);
  const props = {props};
  useEffect(() => {{ ref.current?.click(); }});
  return {element};
}}
"#
        )
    };
    let button = "<button ref={ref} {...props}>{n}</button>";
    assert!(loop_claims(&src("{ onClick: () => setN(n + 1) }", button)) > 0);
    // A member React does not call is no listener.
    assert_eq!(
        loop_claims(&src(
            "{ title: \"t\", describe: () => setN(n + 1) }",
            button
        )),
        0
    );
    // A spread on a component element is the child's to call: unchanged.
    let child = "<Child {...props} />";
    let with_child = format!(
        "{}\nfunction Child(p: {{ onClick?: () => void }}) {{ return <i>{{String(!!p)}}</i>; }}\n",
        src("{ onClick: () => setN(n + 1) }", child)
    );
    assert_eq!(loop_claims(&with_child), 0);
}

#[test]
fn a_click_or_a_submission_fires_what_activation_behaviour_fires_alone() {
    // #427: a click fires the `click` and what the activation behaviour of
    // any element fires before it returns — a checkbox's `input` and
    // `change`, a submit button's submission, a reset, a command, a popover
    // or dialog toggle, a navigation, a focus move —, a submission its
    // `invalid`, `submit` and `formdata`. A keydown, resize, scroll or
    // storage listener runs on a user's or the browser's event only. (The
    // oracle renders into a container no document holds, where a checkbox's
    // activation and a submit button's submission fire nothing: these
    // readings are pinned here.)
    for trigger in [
        "document.body.click();",
        "form.requestSubmit();",
        r#"document.dispatchEvent(new MouseEvent("click"));"#,
    ] {
        for event in [
            "keydown",
            "keyup",
            "resize",
            "scroll",
            "storage",
            "pointerdown",
        ] {
            assert_eq!(
                loop_claims(&listening_to(event, trigger)),
                0,
                "{event} {trigger}"
            );
        }
    }
    for event in [
        "click",
        "change",
        "input",
        "submit",
        "formdata",
        "reset",
        "beforetoggle",
        "focusin",
    ] {
        assert!(
            loop_claims(&listening_to(event, "button.click();")) > 0,
            "{event}"
        );
    }
    // A link's navigation fires `popstate` at the window, which a document
    // listener never hears (#428).
    assert!(loop_claims(&listening_on("window", "popstate", "button.click();")) > 0);
    assert_eq!(loop_claims(&listening_to("popstate", "button.click();")), 0);
    for event in ["submit", "formdata", "invalid", "focusin"] {
        assert!(
            loop_claims(&listening_to(event, "form.requestSubmit();")) > 0,
            "{event}"
        );
    }
    assert_eq!(
        loop_claims(&listening_to("click", "form.requestSubmit();")),
        0,
        "a submission fires no click"
    );
    // React's `onSubmit` on the form a program button clicks: the
    // submission runs it in the effect.
    let src = r#"
import { useEffect, useRef, useState } from "react";
export function App() {
  const [n, setN] = useState<unknown>(0);
  const ref = useRef<HTMLButtonElement>(null);
  useEffect(() => { ref.current?.click(); });
  return (
    <form onSubmit={(e) => { e.preventDefault(); setN({}); }}>
      {String(!!n)}
      <button ref={ref} type="submit">go</button>
    </form>
  );
}
"#;
    assert!(loop_claims(src) > 0, "the submit button's form submits");
    let keydown = src.replace("onSubmit=", "onKeyDown=");
    assert_eq!(loop_claims(&keydown), 0, "no click fires a keydown");
}

fn jsx_case(trigger: &str, deps: &str, handler: &str) -> String {
    format!(
        r#"
import {{ useEffect, useRef, useState }} from "react";
export function App() {{
  const [n, setN] = useState(0);
  const ref = useRef(null);
  useEffect(() => {{
    {trigger}
  }}{deps});
  return <button ref={{ref}} onClick={{() => {handler}}}>{{n}}</button>;
}}
"#
    )
}

#[test]
fn a_dispatch_runs_the_components_jsx_handlers_of_that_event() {
    // #277: `click()` in an effect with no deps runs `onClick`, whose write
    // re-renders: a possible loop, never a certain one.
    let src = jsx_case("ref.current.click();", "", "setN(n + 1)");
    let claims = loop_severities(&src);
    assert!(!claims.is_empty());
    assert!(claims.iter().all(|s| *s == Severity::Warning), "{claims:?}");
    // `focus()` fires no `click`; a mount-only effect firing a constant
    // write settles.
    assert_eq!(
        loop_claims(&jsx_case("ref.current.focus();", "", "setN(n + 1)")),
        0
    );
    assert_eq!(
        loop_claims(&jsx_case("ref.current.click();", ", []", "setN(1)")),
        0
    );
}

#[test]
fn without_a_dispatch_the_listener_is_event_only() {
    assert_eq!(loop_claims(&with_trigger("")), 0);
}

/// Every row of the loop rules on `component`, Info included.
fn rows_on(src: &str, component: &str) -> Vec<reactant::rules::Diagnostic> {
    use oxc_allocator::Allocator;
    use oxc_parser::{ParseOptions, Parser};
    use oxc_span::SourceType;

    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, src, SourceType::tsx())
        .with_options(ParseOptions::default())
        .parse();
    let path = std::path::Path::new("test.tsx");
    let components = lower_program(&ret.program, src, path, &mut Default::default());
    let r = analyze_program(
        ComponentRegistry::from_components(components),
        HookRegistry::new(),
        RootStrategy::Heuristic,
        &Config::default(),
    );
    let ctx = RuleCtx::new(&r, r.component_named(component).unwrap());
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
        .collect()
}

#[test]
fn the_writes_of_one_dispatch_are_one_row_of_its_call() {
    // #407: the render's click reaches two listeners, each writing its own
    // state with the event: one row, at the click, listing both setters.
    let src = r#"
import { useEffect, useRef, useState } from "react";
export function App() {
  const [a, setA] = useState<unknown>(0);
  const [b, setB] = useState<unknown>(0);
  const [m, setM] = useState(0);
  const ref = useRef<HTMLButtonElement>(null);
  useEffect(() => { setM(1); }, []);
  ref.current?.click();
  return <div onClick={setB}><button ref={ref} onClick={setA}>{m}</button></div>;
}
"#;
    let rows: Vec<_> = rows_on(src, "App")
        .into_iter()
        .filter(|d| d.rule == "setter-in-render")
        .collect();
    assert_eq!(rows.len(), 1, "{rows:?}");
    let row = &rows[0];
    assert!(row.dispatch.is_some());
    assert_eq!(row.setters.len(), 2, "{:?}", row.setters);
    assert!(
        row.message.contains("fires events during render"),
        "{}",
        row.message
    );
    assert!(!row.message.contains("called directly"));
}

#[test]
fn a_focus_on_a_host_ref_reaches_its_path_and_every_blur_listener() {
    // #407, N2: the effect focuses its own input. An ancestor's `onFocus`
    // is on the path; a leaf input elsewhere hears no focus, but its
    // `onBlur` may (it may hold the focus).
    let src = |listener: &str, wrapper: &str| {
        format!(
            r#"
import {{ useEffect, useRef, useState }} from "react";
export function App() {{
  const [x, setX] = useState<unknown>(0);
  const ref = useRef<HTMLInputElement>(null);
  useEffect(() => {{ ref.current?.focus(); }});
  return <div {wrapper}>{{String(!!x)}}<input ref={{ref}} /><input {listener} /></div>;
}}
"#
        )
    };
    let claimed = |s: &str| {
        claims_on(s, "App")
            .iter()
            .any(|(rule, _)| rule == "infinite-loop")
    };
    assert!(
        claimed(&src("", "onFocus={() => setX({})}")),
        "the ancestor's onFocus"
    );
    assert!(
        !claimed(&src("onFocus={() => setX({})}", "")),
        "a leaf's onFocus"
    );
    assert!(
        claimed(&src("onBlur={() => setX({})}", "")),
        "a leaf's onBlur"
    );
}

/// The Warning or Error loop claims of every loop rule on `component`, the
/// components no element renders the roots (a child gets its parent's
/// props).
fn claims_on(src: &str, component: &str) -> Vec<(String, Severity)> {
    use oxc_allocator::Allocator;
    use oxc_parser::{ParseOptions, Parser};
    use oxc_span::SourceType;

    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, src, SourceType::tsx())
        .with_options(ParseOptions::default())
        .parse();
    assert!(ret.diagnostics.is_empty(), "{:?}", ret.diagnostics);
    let path = std::path::Path::new("test.tsx");
    let components = lower_program(&ret.program, src, path, &mut Default::default());
    let r = analyze_program(
        ComponentRegistry::from_components(components),
        HookRegistry::new(),
        RootStrategy::Heuristic,
        &Config::default(),
    );
    let ctx = RuleCtx::new(&r, r.component_named(component).unwrap());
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
        .map(|d| (d.rule.to_string(), d.severity()))
        .collect()
}

#[test]
fn a_dispatch_runs_a_setter_handed_as_the_listener() {
    // #407: the render clicks its own button, whose `onClick` is the setter.
    let src = r#"
import { useEffect, useRef, useState } from "react";
export function App() {
  const [n, setN] = useState<unknown>(0);
  const [m, setM] = useState(0);
  const ref = useRef<HTMLButtonElement>(null);
  useEffect(() => { setM(1); }, []);
  ref.current?.click();
  return <button ref={ref} onClick={setN}>{m}{String(!!n)}</button>;
}
"#;
    let claims = claims_on(src, "App");
    assert!(
        claims.contains(&("setter-in-render".into(), Severity::Warning)),
        "{claims:?}"
    );
    // A focus fires no `click`: React never runs `onClick` for it.
    assert!(claims_on(&src.replace(".click()", ".focus()"), "App").is_empty());
    // A click from a handler runs the setter at event time.
    let handled = src.replace(
        "ref.current?.click();\n  return <button",
        "return <><button onClick={() => ref.current?.click()}>go</button><button",
    );
    let handled = handled.replace("</button>;", "</button></>;");
    assert!(claims_on(&handled, "App").is_empty(), "{handled}");
}

#[test]
fn a_dispatch_runs_the_listeners_of_another_component() {
    // #407: the child's render clicks its button, whose `onClick` is the
    // parent's setter; and a click bubbles to the parent's `onClick`.
    let child_button = r#"
import { useEffect, useRef, useState } from "react";
function Child({ onOpen }: { onOpen: (e: unknown) => void }) {
  const ref = useRef<HTMLButtonElement>(null);
  ref.current?.click();
  return <button ref={ref} onClick={onOpen}>open</button>;
}
export function App() {
  const [n, setN] = useState<unknown>(0);
  const [m, setM] = useState(0);
  useEffect(() => { setM(1); }, []);
  return <div>{m}{String(!!n)}<Child onOpen={setN} /></div>;
}
"#;
    assert!(
        claims_on(child_button, "Child")
            .contains(&("cross-setter-in-render".into(), Severity::Warning)),
    );
    let bubbles = r#"
import { useEffect, useRef, useState } from "react";
function Child() {
  const ref = useRef<HTMLButtonElement>(null);
  ref.current?.click();
  return <button ref={ref}>go</button>;
}
export function App() {
  const [n, setN] = useState(0);
  const [m, setM] = useState(0);
  useEffect(() => { setM(1); }, []);
  return <div onClick={() => setN((x) => x + 1)}>{n}{m}<Child /></div>;
}
"#;
    assert!(
        claims_on(bubbles, "Child").contains(&("cross-setter-in-render".into(), Severity::Warning)),
    );
}

#[test]
fn a_dispatch_runs_a_package_hooks_listener() {
    // #407: `useOnClickOutside` runs its handler from a document listener,
    // which the render's dispatch reaches.
    let src = r#"
import { useEffect, useRef, useState } from "react";
import { useOnClickOutside } from "usehooks-ts";
export function App() {
  const [n, setN] = useState(0);
  const [m, setM] = useState(0);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => { setM(1); }, []);
  if (m) {
    const ev = document.createEvent("Event");
    ev.initEvent("mousedown", true, true);
    document.body.dispatchEvent(ev);
  }
  useOnClickOutside(ref, () => setN(n + 1));
  return <div ref={ref}>{n}</div>;
}
"#;
    assert!(
        claims_on(src, "App").contains(&("setter-in-render".into(), Severity::Warning)),
        "{:?}",
        claims_on(src, "App")
    );
}
