//! End-to-end tests for the `always-unstable-deps` rule.
//!
//! Fires when at least one dep in `useEffect`/`useMemo`/`useCallback` is a fresh
//! reference each render (object/array/function literal) `Object.is` differs
//! every render, so the hook re-runs regardless of the other deps.

use oxc_allocator::Allocator;
use oxc_parser::{ParseOptions, Parser};
use oxc_span::SourceType;
use reactant::rules::RuleCtx;

use reactant::{
    domains::StateValueTransfer,
    engine::{Config, analyze_component},
    lowering::lower_program,
    rules::{AlwaysUnstableDeps, Rule},
};

fn make_prog(
    name: &str,
    result: reactant::engine::AnalysisResult<reactant::domains::StateValue>,
) -> reactant::engine::ProgramAnalysisResult {
    reactant::engine::ProgramAnalysisResult::single(name, result)
}

fn hits(src: &str) -> usize {
    messages(src).len()
}

fn messages(src: &str) -> Vec<String> {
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
    assert!(!components.is_empty(), "no component detected");
    components
        .into_iter()
        .flat_map(|comp| {
            let name = comp.name.clone();
            let result = analyze_component(comp, &StateValueTransfer, &Config::default());
            let prog = make_prog(&name, result);
            AlwaysUnstableDeps
                .check(&RuleCtx::new(&prog, prog.component_named(&name).unwrap()))
                .into_iter()
                .map(|d| d.message)
                .collect::<Vec<_>>()
        })
        .collect()
}

// ── True positives ────────────────────────────────────────────────────────────

#[test]
fn effect_inline_object_dep_fires() {
    let h = hits(
        r#"
        import { useEffect } from "react";
        function C() {
            useEffect(() => {}, [{ a: 1 }]);
            return <div/>;
        }
        "#,
    );
    assert_eq!(h, 1, "inline-object dep must fire");
}

#[test]
fn effect_inline_array_dep_fires() {
    let h = hits(
        r#"
        import { useEffect } from "react";
        function C() {
            useEffect(() => {}, [[]]);
            return <div/>;
        }
        "#,
    );
    assert_eq!(h, 1, "inline-array dep must fire");
}

#[test]
fn effect_inline_fn_dep_fires() {
    let h = hits(
        r#"
        import { useEffect } from "react";
        function C() {
            useEffect(() => {}, [() => 0]);
            return <div/>;
        }
        "#,
    );
    assert_eq!(h, 1, "inline-fn dep must fire");
}

#[test]
fn memo_inline_object_dep_fires() {
    let h = hits(
        r#"
        import { useMemo } from "react";
        function C() {
            const v = useMemo(() => 1, [{}]);
            return <p>{v}</p>;
        }
        "#,
    );
    assert_eq!(h, 1, "useMemo inline-object dep must fire");
}

#[test]
fn callback_inline_array_dep_fires() {
    let h = hits(
        r#"
        import { useCallback } from "react";
        function C() {
            const cb = useCallback(() => 1, [[]]);
            return <button onClick={cb}>x</button>;
        }
        "#,
    );
    assert_eq!(h, 1, "useCallback inline-array dep must fire");
}

// ── True negatives ────────────────────────────────────────────────────────────

#[test]
fn stable_dep_no_fire() {
    let h = hits(
        r#"
        import { useState, useEffect } from "react";
        function C() {
            const [n, setN] = useState(0);
            useEffect(() => {}, [n]);
            return <div>{n}</div>;
        }
        "#,
    );
    assert_eq!(h, 0, "stable dep must not fire");
}

#[test]
fn empty_deps_no_fire() {
    let h = hits(
        r#"
        import { useEffect } from "react";
        function C() {
            useEffect(() => {}, []);
            return <div/>;
        }
        "#,
    );
    assert_eq!(h, 0, "empty deps must not fire");
}

#[test]
fn no_deps_arg_no_fire() {
    let h = hits(
        r#"
        import { useEffect } from "react";
        function C() {
            useEffect(() => {});
            return <div/>;
        }
        "#,
    );
    assert_eq!(h, 0, "no deps arg must not fire");
}

#[test]
fn mixed_deps_one_unstable_fires() {
    // The stable `n` does NOT rescue the fresh-object dep: `Object.is` still
    // differs every render, so the effect re-runs regardless.
    let h = hits(
        r#"
        import { useState, useEffect } from "react";
        function C() {
            const [n, setN] = useState(0);
            useEffect(() => {}, [{}, n]);
            return <div>{n}</div>;
        }
        "#,
    );
    assert_eq!(
        h, 1,
        "one unstable ref dep must fire even alongside a stable dep"
    );
}

#[test]
fn all_primitive_deps_no_fire() {
    // All deps value-compared → no fresh reference → no fire.
    let h = hits(
        r#"
        import { useState, useEffect } from "react";
        function C() {
            const [n, setN] = useState(0);
            useEffect(() => {}, [n, 42]);
            return <div>{n}</div>;
        }
        "#,
    );
    assert_eq!(h, 0, "all-primitive deps must not fire");
}

// ── Fresh-array method returns (`.map` & co read PerRender, not ⊤; see #22) ──

#[test]
fn map_result_var_dep_fires() {
    // `const items = arr.map(f)` off an array is a fresh array each render —
    // using it as a dep defeats the memo. Pre-fix `Expr::Call` read ⊤ →
    // silent FN.
    let h = hits(
        r#"
        import { useEffect } from "react";
        function C({ n }) {
            const arr = [n, 2];
            const items = arr.map((x) => x * 2);
            useEffect(() => {}, [items]);
            return <div/>;
        }
        "#,
    );
    assert_eq!(h, 1, "map result in deps must fire");
}

#[test]
fn inline_filter_dep_fires() {
    let h = hits(
        r#"
        import { useEffect } from "react";
        function C({ obj }) {
            useEffect(() => {}, [Object.values(obj).filter(Boolean)]);
            return <div/>;
        }
        "#,
    );
    assert_eq!(h, 1, "inline filter call in deps must fire");
}

/// #312: off a receiver not known to be an array, a method named like an
/// array's may be any object's, which may return its receiver: the result
/// is no proof of a new reference at every render.
#[test]
fn array_method_off_a_receiver_of_unknown_kind_stays_silent() {
    for (shape, bind) in [
        ("prop", "const o = arr.map((x) => x * 2);"),
        (
            "chained off a prop",
            "const o = arr.filter(Boolean).map(String);",
        ),
        ("split off a prop", "const o = arr.split(\",\");"),
        ("slice off a prop", "const o = arr.slice();"),
        ("program class", "const o = None.map((x) => x + 1);"),
    ] {
        let h = hits(&format!(
            r#"
            import {{ useEffect }} from "react";
            class NoneImpl {{ none = true; map(_f) {{ return this; }} }}
            const None = new NoneImpl();
            function C({{ arr }}) {{
                {bind}
                useEffect(() => {{}}, [o]);
                return <div/>;
            }}
            "#
        ));
        assert_eq!(h, 0, "{shape}");
    }
}

/// #312: the kind is known through what the heap places — a name bound to
/// a builtin's new array, a chain, a memo returning an array literal — and a
/// string literal's `split`.
#[test]
fn array_method_off_a_known_array_fires() {
    for (shape, bind) in [
        (
            "Object.keys name",
            "const ks = Object.keys(obj); const o = ks.map(String);",
        ),
        (
            "chain",
            "const o = [1, 2].map((x) => x + 1).filter(Boolean);",
        ),
        (
            "memo",
            "const xs = useMemo(() => [1, 2], []); const o = xs.map(String);",
        ),
        ("spread copy", "const o = [...obj.items].map(String);"),
        ("string split", "const o = \"a,b\".split(\",\");"),
    ] {
        let h = hits(&format!(
            r#"
            import {{ useEffect, useMemo }} from "react";
            function C({{ obj }}) {{
                {bind}
                useEffect(() => {{}}, [o]);
                return <div/>;
            }}
            "#
        ));
        assert_eq!(h, 1, "{shape}");
    }
}

#[test]
fn object_keys_dep_fires_but_unknown_receiver_stays_silent() {
    // `Object.keys(x)` is receiver-restricted; `router.keys()` could be
    // anything (⊤, silent).
    let h = hits(
        r#"
        import { useEffect } from "react";
        function C({ obj, router }) {
            useEffect(() => {}, [Object.keys(obj)]);
            useEffect(() => {}, [router.keys()]);
            return <div/>;
        }
        "#,
    );
    assert_eq!(h, 1, "Object.keys fires, unknown .keys() stays silent");
}

#[test]
fn kind_ambiguous_slice_stays_silent() {
    // `id.slice(0, 8)` on a string returns a value-compared *primitive* —
    // claiming a per-render reference would be a false proof. Stays ⊤.
    let h = hits(
        r#"
        import { useEffect } from "react";
        function C({ id }) {
            const prefix = id.slice(0, 8);
            useEffect(() => {}, [prefix]);
            return <div/>;
        }
        "#,
    );
    assert_eq!(h, 0, "kind-ambiguous slice must not fire");
}

#[test]
fn slice_and_concat_of_an_array_fire() {
    // #22: the receiver is an array, so `slice`/`concat` copy it at every
    // render (#312: an array the heap places).
    let h = hits(
        r#"
        import { useEffect } from "react";
        function C({ n }) {
            const items = [3, 1, n];
            const copy = items.slice();
            const more = items.concat([4]);
            useEffect(() => {}, [copy]);
            useEffect(() => {}, [more]);
            return <div/>;
        }
        "#,
    );
    assert_eq!(h, 2, "a copy of an array in deps must fire");
}

#[test]
fn slice_of_a_string_literal_stays_silent() {
    let h = hits(
        r#"
        import { useEffect } from "react";
        function C() {
            const s = "abcdef".slice(1);
            useEffect(() => {}, [s]);
            return <div/>;
        }
        "#,
    );
    assert_eq!(h, 0, "a string's slice is a primitive");
}

#[test]
fn in_place_sort_stays_silent() {
    // `.sort()` returns the RECEIVER (same identity), not a fresh array —
    // the opposite fact. Must not read PerRender.
    let h = hits(
        r#"
        import { useEffect } from "react";
        function C({ arr }) {
            const sorted = arr.sort();
            useEffect(() => {}, [sorted]);
            return <div/>;
        }
        "#,
    );
    assert_eq!(h, 0, "in-place sort returns the receiver, must not fire");
}

#[test]
fn memoized_map_result_stays_silent() {
    // The same `.map` under `useMemo` is recomputed only when `arr` changes —
    // the memo conversion must absorb the PerRender allocation freshness.
    let h = hits(
        r#"
        import { useEffect, useMemo } from "react";
        function C({ arr }) {
            const items = useMemo(() => arr.map((x) => x * 2), [arr]);
            useEffect(() => {}, [items]);
            return <div/>;
        }
        "#,
    );
    assert_eq!(h, 0, "memoized map result must stay silent");
}

// ── Fixture regression ────────────────────────────────────────────────────────

#[test]
fn always_unstable_deps_fixture() {
    let src = std::fs::read_to_string("tests/fixtures/always_unstable_deps.tsx")
        .expect("always_unstable_deps.tsx not found");
    // EffectInlineObjectDep + MemoInlineArrayDep + CallbackInlineFnDep
    // + MixedDepsOneUnstable (the fresh object dep fires despite a stable
    // neighbour) = 4.
    let h = hits(&src);
    assert_eq!(h, 4, "always_unstable_deps.tsx: expected 4 hits");
}

// ── A member dep resolves through the converged heap ─────────────────────────

/// A dep that reads a *member* holding a fresh function only resolves through
/// the component's converged heap. Seeded with an empty one, the read degraded
/// to ⊤ and the rule went silent — a false negative on exactly the shape it
/// exists to catch.
#[test]
fn a_member_dep_holding_a_fresh_function_fires() {
    let h = hits(
        r#"
        import { useEffect } from "react";
        function C() {
            const obj = { f: () => {} };
            useEffect(() => {}, [obj.f]);
            return <div/>;
        }
        "#,
    );
    assert_eq!(h, 1, "`obj.f` is a fresh reference every render");
}

/// The other side: a member holding a primitive is value-compared, and the
/// converged heap must not turn that into a finding.
#[test]
fn a_member_dep_holding_a_primitive_stays_silent() {
    let h = hits(
        r#"
        import { useEffect } from "react";
        function C() {
            const obj = { n: 1 };
            useEffect(() => {}, [obj.n]);
            return <div/>;
        }
        "#,
    );
    assert_eq!(h, 0, "a number member is compared by value");
}

// ── A fact that holds through one call site (#175) ───────────────────────────

/// The findings on `component` once the whole program is analysed top-down:
/// its result is its analysis under the join of every call site's props.
fn program_diags(src: &str, component: &str) -> Vec<reactant::rules::Diagnostic> {
    use reactant::engine::{ComponentRegistry, HookRegistry, RootStrategy, analyze_program};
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
    let prog = analyze_program(
        ComponentRegistry::from_components(components),
        HookRegistry::new(),
        RootStrategy::Heuristic,
        &Config::default(),
    );
    let id = prog.component_named(component).unwrap();
    AlwaysUnstableDeps.check(&RuleCtx::new(&prog, id))
}

/// One parent passes a fresh array, another a module constant. The join of
/// the two is not "a new reference every render", but through `Fresh` the
/// memo really re-runs on every render: the finding names that parent.
#[test]
fn a_prop_fresh_through_one_call_site_is_named_by_that_site() {
    let d = program_diags(
        r#"
        import { useMemo, useState } from "react";
        const EMPTY = [];
        function Child({ items }) {
          const joined = useMemo(() => items.join(","), [items]);
          return <span>{joined}</span>;
        }
        function Stable() {
          return <Child items={EMPTY} />;
        }
        function Fresh({ a }) {
          const [n, setN] = useState(0);
          const items = [a, String(n)];
          return <div onClick={() => setN(n + 1)}><Child items={items} /></div>;
        }
        "#,
        "Child",
    );
    assert_eq!(d.len(), 1, "{d:?}");
    let msg: &str = &d[0].message;
    assert!(msg.contains("when `<Fresh>` renders it"), "{msg}");
    assert!(!msg.contains("Stable"), "{msg}");
}

/// The per-site analysis follows the chain: a memo built from the fresh prop
/// is itself fresh through that site.
#[test]
fn a_memo_chain_from_a_fresh_prop_is_fresh_through_that_site() {
    let d = program_diags(
        r#"
        import { useMemo } from "react";
        const EMPTY = [];
        function Child({ items }) {
          const upper = useMemo(() => items.map((s) => s.toUpperCase()), [items]);
          const count = useMemo(() => upper.length, [upper]);
          return <span>{count}</span>;
        }
        function Stable() {
          return <Child items={EMPTY} />;
        }
        function Fresh({ a }) {
          return <Child items={[a]} />;
        }
        "#,
        "Child",
    );
    assert_eq!(d.len(), 2, "{d:?}");
}

#[test]
fn a_prop_stable_at_every_call_site_stays_silent() {
    let d = program_diags(
        r#"
        import { useMemo } from "react";
        const EMPTY = [];
        const ONE = ["a"];
        function Child({ items }) {
          const joined = useMemo(() => items.join(","), [items]);
          return <span>{joined}</span>;
        }
        function A() {
          return <Child items={EMPTY} />;
        }
        function B() {
          return <Child items={ONE} />;
        }
        "#,
        "Child",
    );
    assert!(d.is_empty(), "{d:?}");
}

#[test]
fn a_member_read_before_the_object_escapes_keeps_its_freshness() {
    // `opts` reaches a callee the analysis does not see after `items` was
    // read off it; the object the next render allocates is not held yet, so
    // `items` is the fresh literal (#258, dub `useTable`'s `columns`).
    let d = program_diags(
        r#"
        import { useMemo } from "react";
        import { format } from "ext";
        export function App() {
          const opts = { items: [1, 2] };
          const { items } = opts;
          const total = useMemo(() => items.length, [items]);
          format(opts);
          return <div>{total}</div>;
        }
        "#,
        "App",
    );
    assert_eq!(d.len(), 1, "{d:?}");
}

#[test]
fn a_member_keeps_the_value_its_literal_puts_there_in_this_pass() {
    // `props.columns` is the memo, fresh every render. An object site keeps
    // the writes made into its objects after their literal (#258), not the
    // value an earlier pass's literal put there — the memo before the
    // fixpoint had computed it (dub `useTable`'s `columns`).
    let d = program_diags(
        r#"
        import { useMemo, useState } from "react";
        export function App() {
          const [w] = useState("w");
          const ws = { w };
          const columns = useMemo(() => [1, 2].filter((c) => c > 0), [ws]);
          const props = { columns };
          const { columns: cols } = props;
          const normalized = useMemo(() => cols.map((c) => c), [cols]);
          return <div>{normalized.length}</div>;
        }
        "#,
        "App",
    );
    assert_eq!(d.len(), 2, "{d:?}");
}

#[test]
fn a_spread_in_deps_is_judged_by_its_elements() {
    // #272: React compares the elements a spread supplies, never its source.
    // A fresh array of the caller's deps (`Array.isArray(d) ? d : []`) is no
    // fresh dep; an array the heap places, whose element is a new object at
    // every render, is.
    let opaque = hits(
        r#"
        import { useCallback } from "react";
        function C({ d, store }) {
            const deps = Array.isArray(d) ? d : [];
            const cb = useCallback(() => store.get(), [...deps, store]);
            return <div onClick={cb}/>;
        }
        "#,
    );
    assert_eq!(opaque, 0, "the source array is not compared");
    let empty = hits(
        r#"
        import { useMemo } from "react";
        function C() {
            const deps = [];
            const v = useMemo(() => 1, [...deps]);
            return <div>{v}</div>;
        }
        "#,
    );
    assert_eq!(empty, 0, "a fresh empty array supplies no element");
    let fresh = hits(
        r#"
        import { useMemo } from "react";
        function C() {
            const deps = [{ a: 1 }];
            const v = useMemo(() => 1, [...deps]);
            return <div>{v}</div>;
        }
        "#,
    );
    assert_eq!(fresh, 1, "its one element is a new object every render");
}

/// A dep that is a new array wherever it is one, and `undefined` (or the
/// falsy part of an opaque value) elsewhere: the memo re-runs at every render
/// where the value exists. One fact for the spellings (#301). `a?.map(f)`
/// off a prop is no longer one: its receiver may be any object (#312).
#[test]
fn a_dep_fresh_wherever_it_holds_an_object_is_reported_as_such() {
    for (shape, bind) in [
        ("&&", "const p = a && Object.keys(a);"),
        ("ternary", "const p = c ? [c] : undefined;"),
    ] {
        let found = messages(&format!(
            r#"
            import {{ useMemo }} from "react";
            function C({{ a, c }}) {{
                {bind}
                const t = useMemo(() => p?.length, [p]);
                return <div>{{t}}</div>;
            }}
            "#
        ));
        assert_eq!(found.len(), 1, "{shape}: {found:?}");
        assert!(
            found[0].contains("a new reference at every render where it holds an object"),
            "{shape}: {found:?}"
        );
    }
}

/// A must-fresh dep keeps its wording, and a may-fresh one beside it is named
/// after it rather than dropped.
#[test]
fn a_dep_fresh_wherever_it_holds_an_object_is_named_beside_a_fresh_one() {
    let found = messages(
        r#"
        import { useMemo } from "react";
        function C({ a, x }) {
            const p = a && Object.keys(a);
            const q = { x };
            const t = useMemo(() => [p, q], [p, q]);
            return <div>{t.length}</div>;
        }
        "#,
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].starts_with("this memo depends on `q`, a new reference every render,")
            && found[0].contains("it also depends on `p`, a new reference at every render where"),
        "{found:?}"
    );
}

/// The may fact needs every object the dep can be to be a fresh one: a
/// stable alternative, a setter, `a ?? []`, `a || []`, a memo over the
/// chain or the prop itself say nothing.
#[test]
fn a_dep_that_may_be_a_stable_object_stays_silent() {
    for (shape, bind) in [
        ("stable alternative", "const p = c ? a?.map((x) => x) : s;"),
        ("setter alternative", "const p = c ? setX : [1];"),
        ("??", "const p = a ?? [];"),
        ("||", "const p = a || [];"),
        ("memo", "const p = useMemo(() => a?.map((x) => x), [a]);"),
        ("prop", "const p = a;"),
    ] {
        let found = messages(&format!(
            r#"
            import {{ useMemo, useState }} from "react";
            function C({{ a, c, s }}) {{
                const [, setX] = useState(0);
                {bind}
                const t = useMemo(() => typeof p, [p]);
                return <div>{{t}}</div>;
            }}
            "#
        ));
        assert!(found.is_empty(), "{shape}: {found:?}");
    }
}

/// A member written into an object a ref keeps is found there by later
/// renders: the function one render stored is no new one at the next.
#[test]
fn a_function_kept_in_a_ref_object_stays_silent() {
    let found = messages(
        r#"
        import { useEffect, useRef } from "react";
        function C({ onKey }) {
            const kept = useRef({ onKey });
            kept.current.onKey = onKey;
            if (!kept.current.stable) {
                kept.current.stable = (e) => kept.current.onKey(e);
            }
            const stable = kept.current.stable;
            useEffect(() => {
                window.addEventListener("keydown", stable);
                return () => window.removeEventListener("keydown", stable);
            }, [stable]);
            return null;
        }
        "#,
    );
    assert!(found.is_empty(), "{found:?}");
}
