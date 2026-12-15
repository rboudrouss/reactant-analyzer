//! React's own hooks, run as their models state them (#496, ADR-050).

use reactant::{
    engine::{Config, RootStrategy},
    resolver::{DefaultImportResolver, MemFileSystem, analyze_lowered, lower_files_with},
    rules::{Diagnostic, ProgramCache, RuleRegistry},
};

/// The findings of the component `C` of `src`.
fn findings(src: &str) -> Vec<Diagnostic> {
    let file = std::path::PathBuf::from("App.tsx");
    let fs = MemFileSystem::from_map([(file.clone(), src.to_string())]);
    let lowered = lower_files_with(&fs, &[file], &DefaultImportResolver::default());
    let result = analyze_lowered(lowered, RootStrategy::AllComponents, Config::default());
    let component = result.component_named("C").expect("a component `C`");
    RuleRegistry::natives()
        .check_component(&ProgramCache::new(&result), component)
        .diagnostics
}

/// The rules of the Warnings and Errors of `src`.
fn claims(src: &str) -> Vec<String> {
    findings(src)
        .iter()
        .filter(|d| d.severity() != reactant::rules::Severity::Info)
        .map(|d| d.rule.to_string())
        .collect()
}

fn limits(src: &str) -> Vec<String> {
    findings(src)
        .into_iter()
        .filter(|d| d.rule == "analysis-limit")
        .map(|d| d.message)
        .collect()
}

#[test]
fn a_transition_started_at_every_commit_loops() {
    let src = r#"
        import * as R from "react";
        function C() {
            const [pending, start] = R.useTransition();
            R.useEffect(() => { start(() => {}); });
            return <i>{String(pending)}</i>;
        }
    "#;
    assert_eq!(claims(src), ["infinite-loop"]);
    assert_eq!(limits(src), Vec::<String>::new());
}

#[test]
fn a_transition_started_by_a_click_is_clean() {
    let src = r#"
        import React, { useState } from "react";
        function C() {
            const [n, setN] = useState(0);
            const [pending, start] = React.useTransition();
            return <b disabled={pending} onClick={() => start(() => setN(n + 1))}>{n}</b>;
        }
    "#;
    assert_eq!(findings(src).len(), 0, "{:?}", findings(src));
}

#[test]
fn a_conditional_hook_of_reacts_is_reported_once() {
    let src = r#"
        import { useActionState } from "react";
        function C({ a, save }) {
            if (a) { const [s] = useActionState(save, null); }
            return <i />;
        }
    "#;
    assert_eq!(claims(src), ["conditional-hook"]);
}

#[test]
fn what_a_model_calls_is_not_the_programs_code() {
    let src = r#"
        import { useActionState, useOptimistic, useState } from "react";
        import { useFormState } from "react-dom";
        function C({ save, initial, messages }) {
            const [state, act] = useActionState(save, initial);
            const [legacy, send] = useFormState(save, { ok: false });
            const [shown, add] = useOptimistic(messages, (all, m) => [...all, m]);
            return <form action={act} onSubmit={() => { add(1); send(state); }}>{shown}{legacy.ok}</form>;
        }
    "#;
    assert_eq!(findings(src).len(), 0, "{:?}", findings(src));
}

#[test]
fn a_snapshot_that_is_new_at_every_call_loops() {
    let src = r#"
        import { useSyncExternalStore } from "react";
        const subscribe = () => () => {};
        function C() {
            const v = useSyncExternalStore(subscribe, () => ({ a: 1 }));
            return <i>{v.a}</i>;
        }
    "#;
    assert_eq!(claims(src), ["infinite-loop"]);
}

#[test]
fn a_store_read_is_not_claimed_to_loop_and_says_what_it_does_not_follow() {
    let src = r#"
        import { useSyncExternalStore } from "react";
        function C({ store }) {
            const wide = useSyncExternalStore(
                (notify) => { window.addEventListener("resize", notify); return () => {}; },
                () => window.matchMedia("(min-width: 600px)").matches,
            );
            const item = useSyncExternalStore(store.subscribe, () => store.get());
            return <i>{item}{String(wide)}</i>;
        }
    "#;
    assert_eq!(claims(src), Vec::<String>::new());
    assert_eq!(limits(src).len(), 2, "{:?}", limits(src));
}

#[test]
fn a_snapshot_read_from_state_moves_with_it() {
    let src = r#"
        import { useEffect, useState, useSyncExternalStore } from "react";
        function C() {
            const [s, setS] = useState({ v: 0 });
            const snap = useSyncExternalStore(() => () => {}, () => s);
            useEffect(() => { setS({ v: 1 }); }, [snap]);
            return <i />;
        }
    "#;
    let loops = claims(src).into_iter().filter(|r| r == "infinite-loop");
    assert_eq!(loops.count(), 2);
}

#[test]
fn an_imperative_handle_is_a_layout_effect_with_the_ref_among_its_deps() {
    let looping = r#"
        import { useImperativeHandle, useRef, useState } from "react";
        function C() {
            const ref = useRef(null);
            const [n, setN] = useState(0);
            useImperativeHandle(ref, () => { setN((c) => c + 1); return {}; });
            return <i>{n}</i>;
        }
    "#;
    assert_eq!(claims(looping), ["infinite-loop"]);
    let stale = r#"
        import { useImperativeHandle } from "react";
        function C({ ref, value }) {
            useImperativeHandle(ref, () => ({ read: () => value }), []);
            return <i />;
        }
    "#;
    assert_eq!(claims(stale), ["missing-deps"]);
}

#[test]
fn a_transition_costs_the_program_no_inlining_depth() {
    let src = r#"
        import { useTransition } from "react";
        function C({ reset }) {
            const [pending, start] = useTransition();
            return <b disabled={pending} onClick={() => start(() => { reset(); })} />;
        }
    "#;
    assert_eq!(limits(src), Vec::<String>::new());
}

#[test]
fn what_a_model_hands_over_is_no_setter_of_the_program() {
    let src = r#"
        import { useTransition } from "react";
        import { useForm } from "some-form-package";
        function C() {
            const [pending, start] = useTransition();
            const form = useForm({ onSubmit: () => start(() => {}) });
            return <i>{String(pending)}</i>;
        }
    "#;
    let rows: Vec<_> = findings(src)
        .into_iter()
        .filter(|d| d.rule.contains("setter-in-render"))
        .map(|d| d.message)
        .collect();
    assert_eq!(rows, Vec::<String>::new());
}
