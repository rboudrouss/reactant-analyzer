//! Library stores as one slot the analysis does not own (ADR-046, #298): a
//! held hook result reads the store, a visible mover writes it. The loops
//! below were missed when a held dep had no trigger row; the settling shapes
//! stay silent. React's verdicts for the react-router shapes are pinned by
//! the `store-router-*` oracle cases.
use reactant::{
    engine::{ComponentRegistry, Config, HookRegistry, ProgramAnalysisResult, RootStrategy},
    lowering::lower_program,
    registry::SummaryRegistry,
    rules::{RuleCtx, Severity, all_rules},
};

fn analyze(src: &str) -> ProgramAnalysisResult {
    use oxc_allocator::Allocator;
    use oxc_parser::{ParseOptions, Parser};
    use oxc_span::SourceType;

    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, src, SourceType::tsx())
        .with_options(ParseOptions::default())
        .parse();
    assert!(
        ret.diagnostics.is_empty(),
        "parse errors: {:?}",
        ret.diagnostics
    );
    let components = lower_program(
        &ret.program,
        src,
        std::path::Path::new("test.tsx"),
        &mut Default::default(),
    );
    reactant::engine::analyze_program(
        ComponentRegistry::from_components(components),
        HookRegistry::new(),
        RootStrategy::AllComponents,
        &Config {
            summary_registry: SummaryRegistry::new_with_common(),
            ..Config::default()
        },
    )
}

/// The loop findings of `component`: `(rule, severity, message)`.
fn loops(result: &ProgramAnalysisResult, component: &str) -> Vec<(String, Severity, String)> {
    let ctx = RuleCtx::new(result, result.component_named(component).unwrap());
    all_rules()
        .iter()
        .flat_map(|r| r.check(&ctx))
        .filter(|d| d.rule.ends_with("infinite-loop"))
        .map(|d| (d.rule.to_string(), d.severity(), d.message.clone()))
        .collect()
}

/// One Warning `infinite-loop` on `component`, the level a store write allows.
fn assert_store_loop(src: &str, component: &str) {
    let result = analyze(src);
    let found = loops(&result, component);
    assert!(
        found
            .iter()
            .any(|(r, s, _)| r == "infinite-loop" && *s == Severity::Warning),
        "{found:?}"
    );
    assert!(
        found.iter().all(|(_, s, _)| *s != Severity::Error),
        "nothing that rests on the store is an Error: {found:?}"
    );
}

fn assert_silent(src: &str, component: &str) {
    let result = analyze(src);
    let found = loops(&result, component);
    assert!(found.is_empty(), "{found:?}");
}

/// p5: the effect on `[location]` navigates, so the location moves after
/// every commit and the effect runs again (#298).
#[test]
fn an_effect_on_the_location_that_navigates_loops() {
    assert_store_loop(
        r#"
        import { useEffect, useState } from "react";
        import { useLocation, useNavigate } from "react-router-dom";
        export function C() {
          const location = useLocation();
          const navigate = useNavigate();
          const [seen, setSeen] = useState<string[]>([]);
          useEffect(() => {
            setSeen((s) => [...s, location.pathname]);
            navigate("/x/" + Math.random());
          }, [location]);
          return <p>{seen.length}</p>;
        }
        "#,
        "C",
    );
}

/// p18: Next's `useSearchParams` and the app router's `push`, with no state
/// at all: a loop through the store alone.
#[test]
fn a_store_only_loop_through_the_app_router_is_claimed() {
    assert_store_loop(
        r#"
        import { useEffect } from "react";
        import { useRouter, useSearchParams } from "next/navigation";
        export function C() {
          const sp = useSearchParams();
          const router = useRouter();
          useEffect(() => {
            router.push("?t=" + Math.random());
          }, [sp]);
          return null;
        }
        "#,
        "C",
    );
}

/// p27: a memo over the held value feeds the effect's deps; the memo moves
/// with the store.
#[test]
fn a_memo_over_a_held_value_carries_the_store() {
    assert_store_loop(
        r#"
        import { useEffect, useMemo, useState } from "react";
        import { useRouter, useSearchParams } from "next/navigation";
        export function C() {
          const sp = useSearchParams();
          const router = useRouter();
          const q = useMemo(() => ({ x: sp.get("x") }), [sp]);
          const [n, setN] = useState(0);
          useEffect(() => {
            setN((c) => c + 1);
            router.push("?x=" + Math.random());
          }, [q]);
          return <p>{n}</p>;
        }
        "#,
        "C",
    );
}

/// p25: the pages router's `push` is a new closure on every router snapshot
/// (#299), and calling it navigates.
#[test]
fn a_pages_router_push_on_its_own_identity_loops() {
    assert_store_loop(
        r#"
        import { useEffect } from "react";
        import { useRouter } from "next/router";
        export function C() {
          const router = useRouter();
          const push = router.push;
          useEffect(() => {
            push("/x?t=" + Math.random());
          }, [push]);
          return null;
        }
        "#,
        "C",
    );
}

/// p19, the #161 shape: nothing writes the store, so `searchParams` holds and
/// the guarded copy settles. Unchanged.
#[test]
fn a_guarded_copy_of_the_search_params_stays_silent() {
    assert_silent(
        r#"
        import { useEffect, useState } from "react";
        import { useSearchParams } from "next/navigation";
        export function C() {
          const searchParams = useSearchParams();
          const [state, setState] = useState<{ leadId: string | null; open: boolean }>({ leadId: null, open: false });
          useEffect(() => {
            const urlLeadId = searchParams.get("leadId");
            if (urlLeadId && urlLeadId !== state.leadId) {
              setState({ leadId: urlLeadId, open: true });
            } else if (!urlLeadId && state.leadId) {
              setState({ leadId: null, open: false });
            }
          }, [searchParams, state.leadId]);
          return <p>{state.leadId}</p>;
        }
        "#,
        "C",
    );
}

/// A navigator called from a click handler only: with no user event the
/// location never moves (`store-router-navigate-in-handler-settles`).
#[test]
fn a_navigator_in_a_handler_only_stays_silent() {
    assert_silent(
        r#"
        import { useEffect, useState } from "react";
        import { useLocation, useNavigate } from "react-router";
        export function Panel() {
          const location = useLocation();
          const navigate = useNavigate();
          const [seen, setSeen] = useState(0);
          useEffect(() => {
            setSeen((c) => c + 1);
          }, [location]);
          return <button onClick={() => navigate("/x/" + Math.random())}>{seen}</button>;
        }
        "#,
        "Panel",
    );
}

/// Copying the location into state, with nothing navigating, runs once
/// (`store-router-location-copied-settles`).
#[test]
fn a_location_copied_into_state_stays_silent() {
    assert_silent(
        r#"
        import { useEffect, useState } from "react";
        import { useLocation } from "react-router";
        export function Tracker() {
          const location = useLocation();
          const [seen, setSeen] = useState("");
          useEffect(() => {
            setSeen(location.pathname);
          }, [location]);
          return <p>{seen}</p>;
        }
        "#,
        "Tracker",
    );
}

/// Two components: the parent reads the location, the child navigates on the
/// count the parent hands it (`store-router-child-navigates-parent-reads-loops`).
#[test]
fn a_store_loop_across_two_components_is_claimed_on_both() {
    let result = analyze(
        r#"
        import { useEffect, useState } from "react";
        import { useLocation, useNavigate } from "react-router";
        function Child({ n }: { n: number }) {
          const navigate = useNavigate();
          useEffect(() => {
            navigate("/x/" + n);
          }, [n]);
          return <p>{n}</p>;
        }
        export function Parent() {
          const location = useLocation();
          const [n, setN] = useState(0);
          useEffect(() => {
            setN((c) => c + 1);
          }, [location]);
          return <Child n={n} />;
        }
        "#,
    );
    for c in ["Parent", "Child"] {
        let found = loops(&result, c);
        assert!(
            found
                .iter()
                .any(|(r, s, _)| r == "cross-component-infinite-loop" && *s == Severity::Warning),
            "{c}: {found:?}"
        );
    }
}

/// A write under `document` or `window` moves the URL only through their
/// `location`: a page title set on every route change writes no store.
#[test]
fn a_document_write_that_is_not_a_location_writes_no_store() {
    assert_silent(
        r#"
        import { useEffect } from "react";
        import { useLocation } from "react-router-dom";
        export function C() {
          const location = useLocation();
          useEffect(() => {
            document.title = location.pathname;
            document.body.style.overflow = "hidden";
            const clean = document.title.replace("x", "y");
            window.scrollTo(0, clean.length);
          }, [location]);
          return null;
        }
        "#,
        "C",
    );
}

/// `window.location.href = …` and `window.history.pushState(…)` do.
#[test]
fn a_write_through_window_location_or_history_writes_the_store() {
    for write in [
        r#"window.location.href = "/x/" + Math.random();"#,
        r#"window.location = "/x/" + Math.random();"#,
        r#"location.hash = String(Math.random());"#,
        r#"window.history.pushState({}, "", "/x/" + Math.random());"#,
        r#"document.location.assign("/x/" + Math.random());"#,
    ] {
        assert_store_loop(
            &format!(
                r#"
                import {{ useEffect }} from "react";
                import {{ useLocation }} from "react-router-dom";
                export function C() {{
                  const location = useLocation();
                  useEffect(() => {{
                    {write}
                  }}, [location]);
                  return null;
                }}
                "#
            ),
            "C",
        );
    }
}

/// A library's own mutator writes its store (#499): an effect on the
/// library's value that calls it loops in React (`scratch/S68/cases`, the
/// SWR, jotai and redux shapes, and TanStack's under real timers). Each
/// import line and body below is one such program.
#[test]
fn a_library_mutator_in_an_effect_on_its_value_loops() {
    for (imports, body) in [
        (
            r#"import useSWR from "swr";"#,
            r#"const { data, mutate } = useSWR("/k", null);
               useEffect(() => { mutate({ on: Math.random() }, false); }, [data]);"#,
        ),
        (
            r#"import useSWR from "swr";"#,
            r#"const { data, mutate } = useSWR("/k", null);
               useEffect(() => { mutate(); }, [data]);"#,
        ),
        (
            r#"import useSWR from "swr";"#,
            r#"const res = useSWR("/k", null);
               useEffect(() => { res.mutate({ on: Math.random() }, false); }, [res.data]);"#,
        ),
        (
            r#"import useSWR, { useSWRConfig } from "swr";"#,
            r#"const { data } = useSWR("/k", null);
               const { mutate } = useSWRConfig();
               useEffect(() => { mutate("/k", { on: Math.random() }, false); }, [data]);"#,
        ),
        (
            r#"import useSWRImmutable from "swr/immutable";"#,
            r#"const { data, mutate } = useSWRImmutable("/k", null);
               useEffect(() => { mutate({ on: Math.random() }, false); }, [data]);"#,
        ),
        (
            r#"import useSWRInfinite from "swr/infinite";"#,
            r#"const { data, setSize } = useSWRInfinite((i: number) => "/k/" + i, null);
               useEffect(() => { setSize((s: number) => s + 1); }, [data]);"#,
        ),
        (
            r#"import useSWRMutation from "swr/mutation";"#,
            r#"const { data, trigger } = useSWRMutation("/k", null);
               useEffect(() => { trigger(); }, [data]);"#,
        ),
        (
            r#"import { useQuery, useQueryClient } from "@tanstack/react-query";"#,
            r#"const qc = useQueryClient();
               const { data } = useQuery({ queryKey: ["k"], queryFn: () => 1 });
               useEffect(() => { qc.setQueryData(["k"], { on: Math.random() }); }, [data]);"#,
        ),
        (
            r#"import { useQuery, useQueryClient } from "@tanstack/react-query";"#,
            r#"const queryClient = useQueryClient();
               const { data } = useQuery({ queryKey: ["k"], queryFn: () => 1 });
               useEffect(() => { queryClient.invalidateQueries({ queryKey: ["k"] }); }, [data]);"#,
        ),
        (
            r#"import { useQuery } from "@tanstack/react-query";"#,
            r#"const { data, refetch } = useQuery({ queryKey: ["k"], queryFn: () => 1 });
               useEffect(() => { refetch(); }, [data]);"#,
        ),
        (
            r#"import { useMutation } from "@tanstack/react-query";"#,
            r#"const m = useMutation({ mutationFn: async () => 1 });
               useEffect(() => { m.mutate(); }, [m.data]);"#,
        ),
    ] {
        assert_store_loop(
            &format!(
                r#"
                import {{ useEffect }} from "react";
                {imports}
                export function C() {{
                  {body}
                  return null;
                }}
                "#
            ),
            "C",
        );
    }
}

/// jotai's setters and redux's `dispatch` write one store per atom or per
/// reducer, which the one store slot would read as a loop through every
/// effect that reads one atom and writes another (#512): held until atoms
/// are cells. React loops on each of these programs, so #512 flips this test
/// to `assert_store_loop`.
#[test]
fn jotai_and_redux_writers_in_an_effect_on_their_value_are_not_claimed_yet() {
    for (imports, body) in [
        (
            r#"import { atom, useAtom } from "jotai";
               const a = atom(0);"#,
            r#"const [n, setN] = useAtom(a);
               useEffect(() => { setN(n + 1); }, [n]);"#,
        ),
        (
            r#"import { atom, useAtomValue, useSetAtom } from "jotai";
               const a = atom(0);"#,
            r#"const n = useAtomValue(a);
               const setN = useSetAtom(a);
               useEffect(() => { setN((c: number) => c + 1); }, [n]);"#,
        ),
        (
            r#"import { atom, useAtomValue, useStore } from "jotai";
               const a = atom(0);"#,
            r#"const n = useAtomValue(a);
               const store = useStore();
               useEffect(() => { store.set(a, n + 1); }, [n]);"#,
        ),
        (
            r#"import { useDispatch, useSelector } from "react-redux";"#,
            r#"const n = useSelector((s: any) => s.n);
               const dispatch = useDispatch();
               useEffect(() => { dispatch({ type: "inc" }); }, [n]);"#,
        ),
    ] {
        assert_silent(
            &format!(
                r#"
                import {{ useEffect }} from "react";
                {imports}
                export function C() {{
                  {body}
                  return null;
                }}
                "#
            ),
            "C",
        );
    }
}

/// The mutator from a click handler is a user event's write, and a
/// mount-only effect of a component nothing remounts runs once: both settle
/// in React and stay silent.
#[test]
fn a_library_mutator_in_a_handler_or_a_mount_only_effect_stays_silent() {
    for body in [
        r#"return <button onClick={() => mutate({ on: Math.random() }, false)}>{String(data)}</button>;"#,
        r#"useEffect(() => { mutate({ on: Math.random() }, false); }, []);
           return <p>{String(data)}</p>;"#,
    ] {
        assert_silent(
            &format!(
                r#"
                import {{ useEffect }} from "react";
                import useSWR from "swr";
                export function C() {{
                  const {{ data, mutate }} = useSWR("/k", null);
                  {body}
                }}
                "#
            ),
            "C",
        );
    }
}

/// A parent that reads a library's value re-renders on every write of its
/// store, so a child it remounts on that value, whose mount-only effect
/// writes the store, mounts again after each write: a ping-pong React loops
/// on (`scratch/S68/cases/ping-pong-*`). Reading the parent as subscribed to
/// the store is what moves the child's props with it.
#[test]
fn a_child_remounted_on_a_library_value_that_writes_it_on_mount_loops() {
    assert_store_loop(
        r#"
        import { useEffect } from "react";
        import useSWR from "swr";
        function A() {
          const { mutate } = useSWR("/k", null);
          useEffect(() => { mutate((d: any) => ({ on: !d?.on }), { revalidate: false }); }, []);
          return <i />;
        }
        export function App() {
          const { data } = useSWR("/k", null);
          return <main>{data?.on ? <A key="x" /> : <A key="y" />}</main>;
        }
        "#,
        "A",
    );
}

/// The jotai form of that ping-pong loops in React too, and is held with the
/// rest of jotai's writers (#512): #512 flips this test to `assert_store_loop`
/// on `A` and `B`.
#[test]
fn a_jotai_child_remounted_on_an_atom_that_writes_it_on_mount_is_not_claimed_yet() {
    let src = r#"
        import { useEffect } from "react";
        import { atom, useAtomValue, useSetAtom } from "jotai";
        const a = atom(0);
        function A() { const set = useSetAtom(a); useEffect(() => { set((c: number) => c + 1); }, []); return <i />; }
        function B() { const set = useSetAtom(a); useEffect(() => { set((c: number) => c + 1); }, []); return <b />; }
        export function App() {
          const v = useAtomValue(a);
          return <main>{v % 2 === 0 ? <A /> : <B />}</main>;
        }
        "#;
    assert_silent(src, "A");
    assert_silent(src, "B");
}

/// The same child kept mounted writes once: React settles, and so does the
/// analysis, with jotai's writers claimed or not (#512).
#[test]
fn a_child_kept_mounted_that_writes_a_library_store_on_mount_stays_silent() {
    assert_silent(
        r#"
        import { useEffect } from "react";
        import { atom, useAtomValue, useSetAtom } from "jotai";
        const a = atom(0);
        function A() { const set = useSetAtom(a); useEffect(() => { set((c: number) => c + 1); }, []); return <i />; }
        export function App() {
          const v = useAtomValue(a);
          return <main>{v}<A /></main>;
        }
        "#,
        "A",
    );
}

/// The `infinite-loop` rows, `rule:severity`, of the program `src` run
/// through the binary: a package's export is read off the file's imports,
/// which only a run of the whole pipeline collects.
fn binary_loops(src: &str) -> Vec<String> {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "reactant-stores-{}-{}",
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
        .filter(|d| d["rule"] == "infinite-loop")
        .map(|d| {
            format!(
                "{}:{}",
                d["rule"].as_str().unwrap(),
                d["severity"].as_str().unwrap()
            )
        })
        .collect()
}

/// SWR's own `mutate` export writes the cache the hook reads, under any
/// import name; called from a click it is a user event's write (#499).
#[test]
fn the_package_mutate_export_writes_the_store() {
    for (import, call) in [
        ("{ mutate }", "mutate"),
        ("{ mutate as revalidate }", "revalidate"),
    ] {
        let found = binary_loops(&format!(
            r#"
            import {{ useEffect }} from "react";
            import useSWR, {import} from "swr";
            export function Page() {{
              const {{ data }} = useSWR("/k", null);
              useEffect(() => {{ {call}("/k", {{ on: Math.random() }}, false); }}, [data]);
              return <main>{{String(data)}}</main>;
            }}
            "#
        ));
        assert_eq!(found, vec!["infinite-loop:warning"], "{import}");
    }
    let found = binary_loops(
        r#"
        import useSWR, { mutate } from "swr";
        export function Page() {
          const { data } = useSWR("/k", null);
          return <button onClick={() => mutate("/k", { on: Math.random() }, false)}>{String(data)}</button>;
        }
        "#,
    );
    assert!(found.is_empty(), "{found:?}");
}

/// The component `C` of a program made of `imports`, then `body` in `C`.
fn program(imports: &str, body: &str) -> String {
    format!(
        r#"
        import {{ useEffect, useMemo, useState }} from "react";
        {imports}
        export function C() {{
          {body}
          return null;
        }}
        "#
    )
}

/// One loop Warning on `C`, whatever its reason.
fn assert_loop_warning(src: &str) {
    let found = loops(&analyze(src), "C");
    assert!(
        found
            .iter()
            .any(|(r, s, _)| r == "infinite-loop" && *s == Severity::Warning),
        "{src}\n{found:?}"
    );
}

/// A cache library hands back the same `data` and `error` until its store
/// is written (#296): an effect that copies them into state settles in
/// React (the `store-swr-*` and `store-tanstack-*` oracle cases), and the
/// read is a row on the store, which nothing writes here.
#[test]
fn an_effect_copying_a_cached_value_into_state_stays_silent() {
    for (imports, body) in [
        (
            r#"import useSWR from "swr";"#,
            r#"const { data } = useSWR("/k", (k: string) => fetch(k).then((r) => r.json()));
               const [v, setV] = useState<any>(null);
               useEffect(() => { setV(data?.x ?? null); }, [data]);"#,
        ),
        (
            r#"import useSWR from "swr";"#,
            r#"const { error } = useSWR("/k", null, { revalidateOnFocus: false, keepPreviousData: true });
               const [v, setV] = useState<any>(null);
               useEffect(() => { setV(error); }, [error]);"#,
        ),
        (
            r#"import useSWRImmutable from "swr/immutable";"#,
            r#"const res = useSWRImmutable("/k", null);
               const [v, setV] = useState<any>(null);
               useEffect(() => { setV({ d: res.data }); }, [res.data]);"#,
        ),
        (
            r#"import useSWRInfinite from "swr/infinite";"#,
            r#"const { data } = useSWRInfinite((i: number) => "/k/" + i, null);
               const [v, setV] = useState<any[]>([]);
               useEffect(() => { setV(data ?? []); }, [data]);"#,
        ),
        (
            r#"import useSWRMutation from "swr/mutation";"#,
            r#"const { data } = useSWRMutation("/k", null);
               const [v, setV] = useState<any>(null);
               useEffect(() => { setV(data); }, [data]);"#,
        ),
        (
            r#"import useSWR from "swr";"#,
            r#"const { data } = useSWR("/k", null);
               const items = useMemo(() => (data ?? []).slice().sort(), [data]);
               const [first, setFirst] = useState<any>(null);
               useEffect(() => { setFirst(items[0]); }, [items]);"#,
        ),
        (
            r#"import { useQuery } from "@tanstack/react-query";"#,
            r#"const [id] = useState(1);
               const { data: groups } = useQuery({ queryKey: ["g", id], queryFn: () => fetch("/g").then((r) => r.json()), enabled: !!id });
               const [sel, setSel] = useState<any[]>([]);
               useEffect(() => { if (groups) setSel(groups.filter((g: any) => g.on)); }, [groups]);"#,
        ),
        (
            r#"import { useSuspenseQuery } from "@tanstack/react-query";"#,
            r#"const q = useSuspenseQuery({ queryKey: ["g"], queryFn: () => 1 });
               const [v, setV] = useState<any>(null);
               useEffect(() => { setV({ d: q.data }); }, [q.data]);"#,
        ),
        (
            r#"import { useInfiniteQuery } from "@tanstack/react-query";"#,
            r#"const { data } = useInfiniteQuery({ queryKey: ["g"], queryFn: () => 1, initialPageParam: 0, getNextPageParam: () => null });
               const [v, setV] = useState<any>(null);
               useEffect(() => { setV(data?.pages); }, [data]);"#,
        ),
        (
            r#"import { useMutation } from "@tanstack/react-query";"#,
            r#"const m = useMutation({ mutationFn: (x: number) => Promise.resolve(x + 1) });
               const [v, setV] = useState<any>(null);
               useEffect(() => { setV(m.data); }, [m.data]);"#,
        ),
    ] {
        let src = program(imports, body);
        let found = loops(&analyze(&src), "C");
        assert!(
            found.iter().all(|(_, s, _)| *s == Severity::Info),
            "{src}\n{found:?}"
        );
    }
}

/// Through a custom hook that hands `data` back untouched, and down to a
/// child that syncs it: the same reference, the same settling copy. Run
/// through the binary, which inlines the file's own hook.
#[test]
fn a_cached_value_through_a_custom_hook_or_a_prop_stays_silent() {
    let found = binary_loops(
        r#"
        import { useEffect, useState } from "react";
        import useSWR from "swr";
        function useItems() { const { data } = useSWR("/items", null); return data; }
        function Child({ data }: { data: any }) {
          const [local, setLocal] = useState<any>(null);
          useEffect(() => { setLocal(data); }, [data]);
          return null;
        }
        export function C() {
          const items = useItems();
          const [sel, setSel] = useState<any>(null);
          useEffect(() => { setSel(items?.[0] ?? null); }, [items]);
          return <Child data={items} />;
        }
        "#,
    );
    assert!(found.is_empty(), "{found:?}");
}

/// What the program computes anew at each render, or an option of the call
/// may: the claim stays. An option that recomputes `data` (`fallbackData`,
/// a `use` middleware, `select`, `placeholderData`), options the analysis
/// cannot read (a spread, a call), a wrapper that rebuilds the object, the
/// whole result object (a new one at each call: SWR
/// `dist/index/index.mjs:670`, TanStack `queryObserver.js:312`).
#[test]
fn a_cached_value_an_option_or_the_program_recomputes_keeps_its_warning() {
    for (imports, body) in [
        (
            r#"import useSWR from "swr";"#,
            r#"const { data } = useSWR("/k", null, { fallbackData: {} });
               const [v, setV] = useState<any>(null);
               useEffect(() => { setV({ d: data }); }, [data]);"#,
        ),
        (
            r#"import useSWR from "swr";"#,
            r#"const fresh = (next: any) => (k: any, f: any, c: any) => ({ ...next(k, f, c), data: {} });
               const { data } = useSWR("/k", null, { use: [fresh] });
               const [v, setV] = useState<any>(null);
               useEffect(() => { setV({ d: data }); }, [data]);"#,
        ),
        (
            r#"import useSWR from "swr"; import { opts } from "some-lib";"#,
            r#"const { data } = useSWR("/k", null, { ...opts });
               const [v, setV] = useState<any>(null);
               useEffect(() => { setV({ d: data }); }, [data]);"#,
        ),
        (
            r#"import useSWR from "swr"; import { options } from "some-lib";"#,
            r#"const { data } = useSWR("/k", options);
               const [v, setV] = useState<any>(null);
               useEffect(() => { setV({ d: data }); }, [data]);"#,
        ),
        (
            r#"import { useQuery } from "@tanstack/react-query";"#,
            r#"const { data } = useQuery({ queryKey: ["d"], queryFn: () => 1, select: (d: number) => new Date(d) });
               const [v, setV] = useState<any>(null);
               useEffect(() => { setV({ at: data }); }, [data]);"#,
        ),
        (
            r#"import { useQuery } from "@tanstack/react-query";"#,
            r#"const { data } = useQuery({ queryKey: ["d"], queryFn: () => 1, placeholderData: () => ({}) });
               const [v, setV] = useState<any>(null);
               useEffect(() => { setV({ d: data }); }, [data]);"#,
        ),
        (
            r#"import { useQuery } from "@tanstack/react-query"; import { todoOptions } from "some-lib";"#,
            r#"const { data } = useQuery(todoOptions(1));
               const [v, setV] = useState<any>(null);
               useEffect(() => { setV({ d: data }); }, [data]);"#,
        ),
        (
            r#"import useSWR from "swr";"#,
            r#"const res = useSWR("/k", null);
               const [v, setV] = useState<any>(null);
               useEffect(() => { setV({ d: res.data }); }, [res]);"#,
        ),
    ] {
        assert_loop_warning(&program(imports, body));
    }
    assert_loop_warning(
        r#"
        import { useEffect, useState } from "react";
        import useSWR from "swr";
        function useUser() { const { data } = useSWR("/me", null); return { ...data }; }
        export function C() {
          const user = useUser();
          const [n, setN] = useState<any>(null);
          useEffect(() => { setN({ name: user.name }); }, [user]);
          return null;
        }
        "#,
    );
}

/// A key that moves with the state the effect writes: the write moves the
/// key, the key moves `data` (a held value carries its arguments' sources,
/// ADR-046 §2), a key getter's included, which SWR calls as it renders
/// (`dist/_internal/index.mjs:80`, `serialize`).
#[test]
fn a_cached_value_keyed_by_the_state_its_effect_writes_loops() {
    for body in [
        r#"const [n, setN] = useState(0);
           const { data } = useSWR(`/k/${n}`, null);
           useEffect(() => { if (data) setN(data.next); }, [data]);"#,
        r#"const [n, setN] = useState(0);
           const { data } = useSWR(() => "/k/" + n, null);
           useEffect(() => { if (data) setN(data.next); }, [data]);"#,
    ] {
        assert_loop_warning(&program(r#"import useSWR from "swr";"#, body));
    }
}

/// A store writer is a value (#508): wherever it goes — a prop, a name a
/// custom hook returns it under, a ref, a joined value, a member read with a
/// literal key, an object in a context — a call of it is the store's write
/// where the call runs. Each program loops in React.
#[test]
fn a_store_writer_is_written_where_its_value_is_called() {
    for src in [
        r#"
        import { useEffect } from "react";
        import useSWR from "swr";
        function Child({ data, save }: any) {
          useEffect(() => { save({ ...data, t: Math.random() }, false); }, [data]);
          return null;
        }
        export function Page() {
          const { data, mutate } = useSWR("/k", null);
          return <Child data={data} save={mutate} />;
        }
        "#,
        r#"
        import { useEffect } from "react";
        import useSWR from "swr";
        function useThing() { const { data, mutate } = useSWR("/k", null); return { thing: data, update: mutate }; }
        export function Page() {
          const { thing, update } = useThing();
          useEffect(() => { update({ t: Math.random() }, false); }, [thing]);
          return null;
        }
        "#,
        r#"
        import { useEffect, useRef } from "react";
        import useSWR from "swr";
        export function Page() {
          const { data, mutate } = useSWR("/k", null);
          const ref = useRef<any>(null);
          ref.current = mutate;
          useEffect(() => { ref.current({ t: Math.random() }, false); }, [data]);
          return null;
        }
        "#,
        r#"
        import { useEffect } from "react";
        import useSWR from "swr";
        const noop = (..._a: any[]) => {};
        export function Page({ live }: { live: boolean }) {
          const { data, mutate } = useSWR("/k", null);
          const f = live ? mutate : noop;
          useEffect(() => { f({ t: Math.random() }, false); }, [data]);
          return null;
        }
        "#,
        r#"
        import { useEffect } from "react";
        import useSWR, { useSWRConfig } from "swr";
        export function Page() {
          const { data } = useSWR("/k", null);
          const cfg = useSWRConfig();
          useEffect(() => { cfg["mutate"]("/k", { t: Math.random() }, false); }, [data]);
          return null;
        }
        "#,
    ] {
        assert_eq!(binary_loops(src), vec!["infinite-loop:warning"], "{src}");
    }
}

/// The twins: the writer called from a child's click, and a parent's
/// closure a child's effect runs that calls no writer (`toast`), write no
/// store.
#[test]
fn a_store_writer_called_on_click_or_a_closure_calling_none_stays_silent() {
    for src in [
        r#"
        import useSWR from "swr";
        function Child({ m }: any) { return <button onClick={() => m({ t: Math.random() }, false)}>go</button>; }
        export function Page() {
          const { data, mutate } = useSWR("/k", null);
          return <main>{String(data)}<Child m={mutate} /></main>;
        }
        "#,
        r#"
        import { useEffect, useState } from "react";
        import useSWR from "swr";
        import { toast } from "some-lib";
        function Child({ onDone, data }: any) { useEffect(() => { onDone(); }, [data]); return null; }
        export function Page() {
          const { data } = useSWR("/k", null);
          return <Child data={data} onDone={() => toast("done")} />;
        }
        "#,
    ] {
        assert!(binary_loops(src).is_empty(), "{src}");
    }
}

/// The writers that move what a held value reads, besides the members of
/// #499: SWR's `cache` and `useSWRMutation`'s `reset`, a client's default
/// options, and a client reached outside `useQueryClient` (a module's)
/// through its method names.
#[test]
fn every_writer_of_a_held_value_writes_the_store() {
    for (imports, body) in [
        (
            r#"import useSWR, { useSWRConfig } from "swr";"#,
            r#"const { data } = useSWR("/k", null);
               const { cache } = useSWRConfig();
               useEffect(() => { cache.delete("/k"); }, [data]);"#,
        ),
        (
            r#"import useSWRMutation from "swr/mutation";"#,
            r#"const { data, reset } = useSWRMutation("/k", null);
               useEffect(() => { reset(); }, [data]);"#,
        ),
        (
            r#"import { useQuery, useQueryClient } from "@tanstack/react-query";"#,
            r#"const qc = useQueryClient();
               const { data } = useQuery({ queryKey: ["k"], queryFn: () => 1 });
               useEffect(() => { qc.setQueryDefaults(["k"], { select: (d: any) => ({ d }) }); }, [data]);"#,
        ),
        (
            r#"import { useQuery } from "@tanstack/react-query"; import { queryClient } from "some-lib";"#,
            r#"const { data } = useQuery({ queryKey: ["k"], queryFn: () => 1 });
               useEffect(() => { queryClient.setQueryData(["k"], { on: Math.random() }); }, [data]);"#,
        ),
        (
            r#"import { useQuery } from "@tanstack/react-query"; import { queryClient } from "some-lib";"#,
            r#"const { data } = useQuery({ queryKey: ["k"], queryFn: () => 1 });
               useEffect(() => { queryClient.clear(); }, [data]);"#,
        ),
    ] {
        assert_store_loop(&program(imports, body), "C");
    }
}

/// What the program's imports decide, read through the whole pipeline: a
/// program that imports SWR's `SWRConfig` anywhere may configure a fallback
/// or a middleware for every call, so no SWR value holds in it; and a
/// TanStack client built in a render writes the one store slot at each
/// render (its default options are new), so the copy's write re-runs it: a
/// tolerated false positive here, where the client is unused.
#[test]
fn a_configured_library_or_a_client_built_in_a_render_keeps_the_claim() {
    let copy = |imports: &str, extra: &str| {
        binary_loops(&format!(
            r#"
            import {{ useEffect, useState }} from "react";
            {imports}
            export function Page() {{
              {extra}
              const {{ data }} = useSWR("/k", null);
              const [v, setV] = useState<any>(null);
              useEffect(() => {{ setV({{ d: data }}); }}, [data]);
              return <main>{{String(v)}}</main>;
            }}
            "#
        ))
    };
    assert!(copy(r#"import useSWR from "swr";"#, "").is_empty());
    assert_eq!(
        copy(r#"import useSWR, { SWRConfig } from "swr";"#, ""),
        vec!["infinite-loop:warning"]
    );
    assert_eq!(
        copy(
            r#"import useSWR from "swr"; import { QueryClient } from "@tanstack/react-query";"#,
            "const client = new QueryClient();"
        ),
        vec!["infinite-loop:warning"]
    );
}

/// The options a call reads through a program helper, TanStack's identity
/// helper, a destructured parameter's default or a spread of it carry no
/// option that recomputes `data` (#296): the copy settles, as React does.
#[test]
fn options_read_through_helpers_and_defaults_hold_the_value() {
    for src in [
        r#"
        import { useEffect, useState } from "react";
        import { queryOptions, useQuery } from "@tanstack/react-query";
        const itemOptions = (id: number) => queryOptions({ queryKey: ["i", id], queryFn: () => Promise.resolve({ name: "a" }) });
        export function Page() {
          const { data } = useQuery(itemOptions(1));
          const [v, setV] = useState<any>(null);
          useEffect(() => { setV(data?.name ?? null); }, [data]);
          return null;
        }
        "#,
        r#"
        import { useEffect, useState } from "react";
        import useSWR from "swr";
        async function fetcher(url: string) { return { url }; }
        function useWorkspace({ swrOpts }: { swrOpts?: any } = {}) {
          const { data: workspace, error } = useSWR("/api/w", fetcher, { dedupingInterval: 60000, ...swrOpts });
          return { ...workspace, id: workspace?.id, error };
        }
        export function Page() {
          const { id } = useWorkspace();
          const [v, setV] = useState<any>(null);
          useEffect(() => { setV({ id }); }, [id]);
          return null;
        }
        "#,
    ] {
        assert!(binary_loops(src).is_empty(), "{src}");
    }
}

fn options_page(pre: &str, setup: &str) -> String {
    format!(
        r#"
        import {{ useEffect, useState }} from "react";
        import useSWR from "swr";
        let c = 0;
        const fresh = () => ({{ t: ++c }});
        {pre}
        export function Page() {{
          const [n, setN] = useState(0);
          {setup}
          const {{ data }} = useSWR("/k", null, opts);
          useEffect(() => {{ setN((x) => x + 1); }}, [data]);
          return null;
        }}
        "#
    )
}

/// Options bound to a name are what their literal writes only while nothing
/// else reaches the object (#296): each of these gives it a `fallbackData`
/// the literal does not name, new at every render.
#[test]
fn options_the_body_changes_hold_no_value() {
    for (pre, setup) in [
        ("", "const opts: any = {}; opts.fallbackData = fresh();"),
        (
            "",
            "const opts: any = {}; const same = opts; same.fallbackData = fresh();",
        ),
        (
            "",
            "const opts: any = {}; Object.assign(opts, { fallbackData: fresh() });",
        ),
        (
            "",
            "const opts: any = {}; Reflect.set(opts, \"fallbackData\", fresh());",
        ),
        (
            "const add = (o: any) => { o.fallbackData = fresh(); };",
            "const opts: any = {}; add(opts);",
        ),
        (
            "",
            "const opts: any = {}; const set = () => { opts.fallbackData = fresh(); }; set();",
        ),
        (
            "",
            "let opts: any = {}; const set = () => { opts = { fallbackData: fresh() }; }; set();",
        ),
        (
            "",
            "const opts: any = { set() { this.fallbackData = fresh(); } }; opts.set();",
        ),
        (
            "",
            "const opts: any = {}; const held = [opts]; held[0].fallbackData = fresh();",
        ),
        (
            "const make = () => { const o: any = {}; o.fallbackData = fresh(); return o; };",
            "const opts = make();",
        ),
        (
            "",
            "const inner: any = {}; const all = { swr: inner }; inner.fallbackData = fresh(); const opts = all.swr;",
        ),
    ] {
        let src = options_page(pre, setup);
        assert_eq!(binary_loops(&src), vec!["infinite-loop:warning"], "{src}");
    }
}

/// The twins: options the body only reads, copies or renames stay what their
/// literal writes.
#[test]
fn options_the_body_only_reads_hold_the_value() {
    for (pre, setup) in [
        (
            "",
            "const opts: any = { dedupingInterval: 1 }; if (opts.dedupingInterval > 2) return null;",
        ),
        (
            "",
            "const base: any = { dedupingInterval: 1 }; const opts = base;",
        ),
        (
            "",
            "const base: any = { dedupingInterval: 1 }; const opts = { ...base, refreshInterval: 0 };",
        ),
        (
            "const make = () => { const o = { dedupingInterval: 1 }; return o; };",
            "const opts = make();",
        ),
        (
            "declare function log(x: any): void;",
            "const all = { id: {}, swr: { dedupingInterval: 1 } }; log(all.id); const opts = all.swr;",
        ),
    ] {
        let src = options_page(pre, setup);
        assert!(binary_loops(&src).is_empty(), "{src}");
    }
}

/// A write its own guard stops (`if (!data) mutate(x)`) settles in React, and
/// so does a write of a value deep-equal to the cached one; a store write is
/// never killed (ADR-046), so both keep the Warning: a tolerated false
/// positive.
#[test]
fn a_guarded_library_mutator_keeps_its_warning() {
    assert_store_loop(
        r#"
        import { useEffect } from "react";
        import useSWR from "swr";
        export function C() {
          const { data, mutate } = useSWR("/k", null);
          useEffect(() => { if (!data) mutate({ on: Math.random() }, false); }, [data]);
          return null;
        }
        "#,
        "C",
    );
}
