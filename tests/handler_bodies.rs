//! Which bodies a handler's walk runs, and when it says it left one out.

use reactant::{
    engine::{Config, RootStrategy},
    resolver::{DefaultImportResolver, MemFileSystem, analyze_lowered, lower_files_with},
    rules::{Diagnostic, ProgramCache, RuleRegistry, Severity},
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

#[test]
fn a_form_action_runs_when_the_form_is_submitted() {
    let src = r#"
        import { useEffect, useState } from "react";
        function C() {
            const [v, setV] = useState(0);
            const [n, setN] = useState(0);
            useEffect(() => { if (v === 1) setN(n + 1); });
            return <form action={() => setV(1)}>{n}</form>;
        }
    "#;
    let claims: Vec<String> = findings(src)
        .iter()
        .filter(|d| d.severity() != Severity::Info)
        .map(|d| d.rule.to_string())
        .collect();
    assert_eq!(claims, ["infinite-loop"]);
}

#[test]
fn a_setter_at_the_inlining_cap_is_no_limit_and_a_call_there_is() {
    let limits = |body: &str| {
        let src = format!(
            r#"
            import {{ useState }} from "react";
            function C() {{
                const [n, setN] = useState(0);
                const run = (f) => f();
                const bump = () => setN(n + 1);
                return <b onClick={{() => run(() => {body})}}>{{n}}</b>;
            }}
            "#
        );
        findings(&src)
            .iter()
            .filter(|d| d.rule == "analysis-limit")
            .count()
    };
    assert_eq!(limits("setN(n + 1)"), 0);
    assert_eq!(limits("bump()"), 1);
}
