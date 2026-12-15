use std::collections::HashMap;

use crate::domains::{AbstractDomain, StateValue};
use crate::ir::expr::{StoreCells, SummaryValue};

// ── HookSummary trait ─────────────────────────────────────────────────────────

/// Abstract summary for a library hook without source.
/// Default `summarize` returns `Top`; override to be more precise.
pub trait HookSummary: Send + Sync {
    fn name(&self) -> &str;

    /// Compute the abstract return value of this hook given abstract arg values.
    /// Default: `Top` (most conservative completely unknown).
    fn summarize(&self, _args: &[StateValue]) -> StateValue {
        StateValue::top()
    }

    /// Named members of the returned object that carry a contract of their own.
    ///
    /// This is the shape libraries actually publish: `useForm()` promises
    /// `setValue` is the same function at every render and promises nothing
    /// about `formState`. Everything not listed reads ⊤, so a member added to
    /// a library after this table was written is never credited with a
    /// stability nobody wrote down.
    ///
    /// Empty means the hook's return has no per-member contract, and
    /// [`Self::summarize`] alone answers for it.
    fn members(&self) -> &'static [(&'static str, SummaryValue)] {
        &[]
    }

    /// The result is ⊤ and moves only on an event the automatic re-render
    /// loop cannot raise — navigation, for a router hook — so a guard over
    /// it holds still across that loop (#161): a write of these cells of
    /// the store (#539), none when the result is not held. Read before
    /// [`Self::members`] and [`Self::summarize`].
    fn held_across_updates(&self) -> StoreCells {
        StoreCells::NONE
    }

    /// The result is a function whose call writes the store (ADR-046), a
    /// navigation (`useNavigate()`): a call through it inside a body the loop
    /// can run moves everything the URL decides (#161). `Some` holds the
    /// result's [`SummaryValue::StoreWriter`]. Read before [`Self::members`]
    /// and [`Self::summarize`].
    fn writer(&self) -> Option<SummaryValue> {
        None
    }

    /// The cells of the store the hook subscribes its component to
    /// (ADR-046, #539): a write of one re-renders the component, which hands
    /// its children new props, whatever its result reads as.
    fn reads_store(&self) -> StoreCells {
        StoreCells::NONE
    }

    /// The options a call may pass that make a held member of the result
    /// computed anew at a render, with no write of the store (SWR's
    /// `fallbackData`, TanStack's `select`): a held member holds only at a
    /// call none of whose arguments may carry one (#296).
    fn unholding_options(&self) -> Option<Unholding> {
        None
    }

    /// The package export through which a program configures what every
    /// call reads, the same options included (SWR's `SWRConfig`): a held
    /// member holds only in a program that never imports it (#296).
    fn configured_by(&self) -> Option<(&'static str, &'static str)> {
        None
    }
}

/// Where a call's options are, and which of them unhold its held members
/// ([`HookSummary::unholding_options`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unholding {
    /// The first argument that may hold options: SWR's key comes first and
    /// is never read as them.
    pub from: usize,
    pub keys: &'static [&'static str],
}

// ── SummaryRegistry ───────────────────────────────────────────────────────────

/// Key: `(package, hook_name)`.  `package = None` for unscoped registrations
/// that match any import source (or hooks defined locally).
type SummaryKey = (Option<String>, String);

/// Registry mapping library hooks to their abstract summaries.
/// Lookup: `(package, name)` exact match first, then `(None, name)` fallback.
pub struct SummaryRegistry {
    summaries: HashMap<SummaryKey, Box<dyn HookSummary>>,
    /// What a package's export is, by `(package, exported name)`, where a
    /// summary says: a store writer the package hands out outright (#499).
    exports: HashMap<(String, String), SummaryValue>,
    /// The package exports that return their first argument, by
    /// `(package, exported name)` (#296).
    identities: std::collections::HashSet<(String, String)>,
}

impl SummaryRegistry {
    pub fn new() -> Self {
        SummaryRegistry {
            summaries: HashMap::new(),
            exports: HashMap::new(),
            identities: std::collections::HashSet::new(),
        }
    }

    /// Does `package`'s export `name` return its first argument?
    pub fn returns_argument(&self, package: &str, name: &str) -> bool {
        self.identities
            .contains(&(package.to_string(), name.to_string()))
    }

    /// Record that `package`'s export `name` is `value`.
    pub fn register_export(&mut self, package: &str, name: &str, value: SummaryValue) {
        self.exports
            .insert((package.to_string(), name.to_string()), value);
    }

    /// What `package`'s export `name` is, if a summary says.
    pub fn export(&self, package: &str, name: &str) -> Option<&SummaryValue> {
        self.exports.get(&(package.to_string(), name.to_string()))
    }

    /// Pre-populate with common TanStack Query, React Router and Next.js
    /// hooks, scoped to their respective NPM packages so they only match
    /// hooks that were actually imported from those packages.
    ///
    /// Registering a hook as ⊤ is not modelling it — it is recording that the
    /// hook is *known*, which is what separates a deliberate imprecision from
    /// the `analysis-limit/unknown-hook` Info that means "we could not even
    /// find this definition".
    pub fn new_with_common() -> Self {
        let mut r = Self::new();
        r.register_for_package("react", Box::new(EffectEventSummary));
        r.register_for_package("react", Box::new(IdSummary));
        r.register_many_for_package("@tanstack/react-query", TANSTACK_HOOKS);
        r.register_many_for_package("react-router-dom", REACT_ROUTER_HOOKS);
        r.register_many_for_package("react-router", REACT_ROUTER_HOOKS);
        r.register_many_for_package("next/navigation", NEXT_NAVIGATION_HOOKS);
        r.register_many_for_package("next/router", &["useRouter"]);
        r.register_many_for_package("next/compat/router", &["useRouter"]);
        // What the URL decides moves only on navigation (#161): the
        // convergence proof reads it as holding still across the automatic
        // loop. Not `useSelectedLayoutSegments`: it builds a new array at
        // each call (next 14.2.5 `client/components/navigation.js:182-231`,
        // `segmentPath = []`), so it stays a known ⊤ hook (#299).
        for name in [
            "useSearchParams",
            "useParams",
            "usePathname",
            "useSelectedLayoutSegment",
        ] {
            r.register_for_package(
                "next/navigation",
                Box::new(HeldSummary(name, StoreCells::URL)),
            );
        }
        for pkg in ["react-router-dom", "react-router"] {
            for name in ["useParams", "useLocation", "useMatch"] {
                r.register_for_package(pkg, Box::new(HeldSummary(name, StoreCells::URL)));
            }
            // `[searchParams, setSearchParams]`: the value moves on navigation
            // only, and the setter is how a body navigates.
            r.register_for_package(
                pkg,
                Box::new(ShapeSummary("useSearchParams", REACT_ROUTER_SEARCH_PARAMS)),
            );
            // Identity unpromised: react-router's `navigate` changes with the
            // location outside a data router.
            r.register_for_package(pkg, Box::new(WriterSummary("useNavigate", URL_WRITER)));
        }

        // Per-member contracts (#94). Registering the *shape* is what lets a
        // destructured `const { setValue } = useForm()` resolve: the container
        // stays ⊤ and each named member answers for itself.
        for hook in ["useForm", "useFormContext"] {
            r.register_for_package(
                "react-hook-form",
                Box::new(ShapeSummary(hook, REACT_HOOK_FORM_MEMBERS)),
            );
        }
        r.register_for_package(
            "next/navigation",
            Box::new(ShapeSummary("useRouter", NEXT_ROUTER_MEMBERS)),
        );
        for pkg in ["next/router", "next/compat/router"] {
            r.register_for_package(
                pkg,
                Box::new(ShapeSummary("useRouter", NEXT_PAGES_ROUTER_MEMBERS)),
            );
        }
        // A library's mutators write the store (ADR-046, #499), in the phase
        // they are called in, as a navigation does. Each keeps the identity
        // claim its member had before it was named a writer: these tables add
        // writes, not identities, and a stability claim is the direction that
        // loses findings.
        // A cache library's result holds the cached reference (#296): its
        // `data` and `error` are one reference between two writes of the
        // store, unless an option of the call or the library's configuration
        // computes them anew at a render.
        let swr = |name, members| CachedShape {
            name,
            members,
            unholding: Some(SWR_UNHOLDING),
            configured_by: Some(("swr", "SWRConfig")),
        };
        r.register_for_package("swr", Box::new(swr("useSWR", SWR_MEMBERS)));
        r.register_for_package(
            "swr/immutable",
            Box::new(swr("useSWRImmutable", SWR_MEMBERS)),
        );
        r.register_for_package(
            "swr/infinite",
            Box::new(swr("useSWRInfinite", SWR_INFINITE_MEMBERS)),
        );
        r.register_for_package(
            "swr/mutation",
            Box::new(swr("useSWRMutation", SWR_MUTATION_MEMBERS)),
        );
        r.register_for_package(
            "swr",
            Box::new(ShapeSummary("useSWRConfig", SWR_CONFIG_MEMBERS)),
        );
        // The package's own `mutate` is the default cache's
        // `internalMutate` bound to it (`config-context…mjs:398`, `:488`,
        // exported from `dist/index/index.mjs:4`).
        r.register_export("swr", "mutate", SWR_STABLE_WRITER);
        // The internal entry hands out the same default cache and its
        // `mutate` (`dist/_internal/index.mjs:2`, `:123`).
        r.register_export("swr/_internal", "mutate", SWR_STABLE_WRITER);
        r.register_export("swr/_internal", "cache", SWR_WRITER);
        r.register_for_package(
            "@tanstack/react-query",
            Box::new(ShapeSummary("useQueryClient", TANSTACK_CLIENT_MEMBERS)),
        );
        // A client the program builds is a store of its own, which every
        // query of its provider reads, its default options included
        // (query-core 5.99.0 `build/modern/queryClient.js:26-33`, `:256-296`).
        for pkg in ["@tanstack/react-query", "@tanstack/query-core"] {
            r.register_export(pkg, "QueryClient", QUERY_WRITER);
        }
        // The options helpers return what they are given (react-query
        // 5.99.0 `build/modern/queryOptions.js:2-4`,
        // `infiniteQueryOptions.js:2-4`): the options a call reads.
        for name in ["queryOptions", "infiniteQueryOptions"] {
            r.identities
                .insert(("@tanstack/react-query".to_string(), name.to_string()));
        }
        let query = |name, members| CachedShape {
            name,
            members,
            unholding: Some(TANSTACK_UNHOLDING),
            configured_by: None,
        };
        for hook in ["useQuery", "useSuspenseQuery"] {
            r.register_for_package(
                "@tanstack/react-query",
                Box::new(query(hook, TANSTACK_QUERY_MEMBERS)),
            );
        }
        for hook in ["useInfiniteQuery", "useSuspenseInfiniteQuery"] {
            r.register_for_package(
                "@tanstack/react-query",
                Box::new(query(hook, TANSTACK_INFINITE_MEMBERS)),
            );
        }
        r.register_for_package(
            "@tanstack/react-query",
            Box::new(CachedShape {
                name: "useMutation",
                members: TANSTACK_MUTATION_MEMBERS,
                unholding: None,
                configured_by: None,
            }),
        );
        r.register_for_package(
            "@mantine/form",
            Box::new(ShapeSummary("useForm", MANTINE_FORM_MEMBERS)),
        );
        // jotai. The setter slot of `useAtom`'s tuple, and the setter
        // `useSetAtom` returns outright — both documented stable for the
        // lifetime of the atom, which is why jotai's own docs omit them from
        // deps arrays. `useAtomValue` is the value and gets no claim.
        r.register_for_package(
            "jotai",
            Box::new(ShapeSummary("useAtom", JOTAI_ATOM_MEMBERS)),
        );
        r.register_for_package("jotai", Box::new(StableRefSummary("useSetAtom")));
        r.register_many_for_package("jotai", &["useAtomValue", "useStore"]);
        // Known, and nothing more. `useDebouncedCallback` is documented to
        // return a memoized callback, but the corpus offers one site to check
        // it against — not enough to write down a stability claim, and a claim
        // is the direction that loses findings. Registering it as ⊤ records
        // only that the hook is *known*, which is what separates a deliberate
        // imprecision from `analysis-limit/unknown-hook`.
        r.register_many_for_package("use-debounce", USE_DEBOUNCE_HOOKS);
        for (pkg, cells, hooks) in STORE_HOOKS {
            for &hook in *hooks {
                r.subscribe(pkg, hook, *cells);
            }
        }
        r
    }

    /// Mark the registered hook `name` of `package` as subscribing its
    /// component to the `cells` of the store ([`HookSummary::reads_store`]).
    fn subscribe(&mut self, package: &str, name: &str, cells: StoreCells) {
        let key = (Some(package.to_string()), name.to_string());
        let inner = self
            .summaries
            .remove(&key)
            .expect("a store hook is registered before it subscribes");
        self.summaries
            .insert(key, Box::new(Subscribed(inner, cells)));
    }

    /// Register a hook summary scoped to a specific NPM package.
    /// Only matches hooks whose import source equals `package`.
    pub fn register_for_package(&mut self, package: impl Into<String>, s: Box<dyn HookSummary>) {
        let key = (Some(package.into()), s.name().to_string());
        self.summaries.insert(key, s);
    }

    /// Register an unscoped hook summary that matches any import source (or none).
    /// Use for hooks defined locally or when the source package is unknown.
    pub fn register(&mut self, s: Box<dyn HookSummary>) {
        let key = (None, s.name().to_string());
        self.summaries.insert(key, s);
    }

    /// Look up a summary for `name` imported from `import_source`.
    /// Tries the scoped entry first, then the unscoped fallback.
    pub fn get(&self, name: &str, import_source: Option<&str>) -> Option<&dyn HookSummary> {
        if let Some(src) = import_source {
            let scoped: SummaryKey = (Some(src.to_string()), name.to_string());
            if let Some(s) = self.summaries.get(&scoped) {
                return Some(s.as_ref());
            }
        }
        let unscoped: SummaryKey = (None, name.to_string());
        self.summaries.get(&unscoped).map(|s| s.as_ref())
    }

    /// Returns `true` if a summary exists for `name` / `import_source` (same lookup order as `get`).
    pub fn contains(&self, name: &str, import_source: Option<&str>) -> bool {
        self.get(name, import_source).is_some()
    }

    fn register_many_for_package(&mut self, package: &'static str, names: &[&'static str]) {
        for &name in names {
            self.summaries.insert(
                (Some(package.to_string()), name.to_string()),
                Box::new(TopSummary(name)),
            );
        }
    }
}

impl Default for SummaryRegistry {
    fn default() -> Self {
        Self::new()
    }
}

// ── Blanket Top-returning summary ─────────────────────────────────────────────

struct TopSummary(&'static str);

impl HookSummary for TopSummary {
    fn name(&self) -> &str {
        self.0
    }
    // summarize returns Top via default
}

/// A hook whose return is ⊤ and moves only on a write of its cells (#161).
struct HeldSummary(&'static str, StoreCells);

impl HookSummary for HeldSummary {
    fn name(&self) -> &str {
        self.0
    }
    fn held_across_updates(&self) -> StoreCells {
        self.1
    }
}

/// A hook whose return is a function whose call writes the store (#161):
/// that [`SummaryValue::StoreWriter`].
struct WriterSummary(&'static str, SummaryValue);

impl HookSummary for WriterSummary {
    fn name(&self) -> &str {
        self.0
    }
    fn writer(&self) -> Option<SummaryValue> {
        Some(self.1.clone())
    }
}

/// A hook that subscribes its component to cells of the store, read as
/// `inner` says otherwise.
struct Subscribed(Box<dyn HookSummary>, StoreCells);

impl HookSummary for Subscribed {
    fn name(&self) -> &str {
        self.0.name()
    }
    fn summarize(&self, args: &[StateValue]) -> StateValue {
        self.0.summarize(args)
    }
    fn members(&self) -> &'static [(&'static str, SummaryValue)] {
        self.0.members()
    }
    fn held_across_updates(&self) -> StoreCells {
        self.0.held_across_updates()
    }
    fn writer(&self) -> Option<SummaryValue> {
        self.0.writer()
    }
    fn reads_store(&self) -> StoreCells {
        self.1
    }
    fn unholding_options(&self) -> Option<Unholding> {
        self.0.unholding_options()
    }
    fn configured_by(&self) -> Option<(&'static str, &'static str)> {
        self.0.configured_by()
    }
}

/// A shaped hook result whose held members are a cached reference of a
/// library (#296): held while no option of the call nor the library's
/// configuration recomputes them at a render.
struct CachedShape {
    name: &'static str,
    members: &'static [(&'static str, SummaryValue)],
    unholding: Option<Unholding>,
    configured_by: Option<(&'static str, &'static str)>,
}

impl HookSummary for CachedShape {
    fn name(&self) -> &str {
        self.name
    }
    fn members(&self) -> &'static [(&'static str, SummaryValue)] {
        self.members
    }
    fn unholding_options(&self) -> Option<Unholding> {
        self.unholding
    }
    fn configured_by(&self) -> Option<(&'static str, &'static str)> {
        self.configured_by
    }
}

/// React's `useEffectEvent`: a new function at every render — `mountEvent`
/// and `updateEvent` each return a fresh closure (react-dom 19.3.1
/// `cjs/react-dom-client.development.js:9060-9082`). What a call of it runs,
/// its argument, outside a render only, is the interpreter's
/// (`QueryContext::hands_back`, `Heap::alloc_event`).
struct EffectEventSummary;

impl HookSummary for EffectEventSummary {
    fn name(&self) -> &str {
        "useEffectEvent"
    }
    fn summarize(&self, _args: &[StateValue]) -> StateValue {
        StateValue::reference(crate::domains::impls::Stability::PerRender)
    }
}

/// React's `useId`: a string — `mountId` concatenates it and stores it as
/// the hook's state, `updateId` returns that state (react-dom 19.3.1
/// `cjs/react-dom-client.development.js:9431-9450`).
struct IdSummary;

impl HookSummary for IdSummary {
    fn name(&self) -> &str {
        "useId"
    }
    fn summarize(&self, _args: &[StateValue]) -> StateValue {
        StateValue::str_top()
    }
}

/// A hook whose return is a reference-stable value.
struct StableRefSummary(&'static str);

impl HookSummary for StableRefSummary {
    fn name(&self) -> &str {
        self.0
    }
    fn summarize(&self, _args: &[StateValue]) -> StateValue {
        StateValue::reference(crate::domains::impls::Stability::Stable)
    }
}

/// A hook whose return object has a published per-member contract.
///
/// The container itself stays ⊤: what these libraries document is that certain
/// *members* keep their identity, not that the object does.
struct ShapeSummary(&'static str, &'static [(&'static str, SummaryValue)]);

impl HookSummary for ShapeSummary {
    fn name(&self) -> &str {
        self.0
    }
    fn members(&self) -> &'static [(&'static str, SummaryValue)] {
        self.1
    }
}

/// react-hook-form's `useForm()` / `useFormContext()`.
///
/// The library documents these as stable for the lifetime of the form, which
/// is why its own docs show them omitted from deps arrays. Deliberately
/// absent: `formState` (a Proxy that changes as the form does), `watch`'s
/// *result*, and anything else — all ⊤.
const REACT_HOOK_FORM_MEMBERS: &[(&str, SummaryValue)] = &[
    ("register", SummaryValue::StableRef),
    ("unregister", SummaryValue::StableRef),
    ("setValue", SummaryValue::StableRef),
    ("getValues", SummaryValue::StableRef),
    ("getFieldState", SummaryValue::StableRef),
    ("setError", SummaryValue::StableRef),
    ("clearErrors", SummaryValue::StableRef),
    ("setFocus", SummaryValue::StableRef),
    ("resetField", SummaryValue::StableRef),
    ("reset", SummaryValue::StableRef),
    ("trigger", SummaryValue::StableRef),
    // `handleSubmit(cb)` returns an event handler; it does not call `cb`.
    ("handleSubmit", SummaryValue::Wrapper { stable: true }),
    ("watch", SummaryValue::StableRef),
    ("control", SummaryValue::StableRef),
];

/// Next.js App Router `useRouter()` — the router object and its methods are
/// documented stable, and apps omit them from deps for exactly that reason.
/// The methods that change the URL are navigators (#161): stable too, and a
/// call through one moves everything the URL decides.
const NEXT_ROUTER_MEMBERS: &[(&str, SummaryValue)] = &[
    ("push", URL_STABLE_WRITER),
    ("replace", URL_STABLE_WRITER),
    ("refresh", SummaryValue::StableRef),
    ("prefetch", SummaryValue::StableRef),
    ("back", URL_STABLE_WRITER),
    ("forward", URL_STABLE_WRITER),
];

/// A navigation: a write of the URL (#539), whose identity is not claimed.
const URL_WRITER: SummaryValue = SummaryValue::StoreWriter {
    stable: false,
    cells: StoreCells::URL,
};
/// A navigation through a function the library promises stable.
const URL_STABLE_WRITER: SummaryValue = SummaryValue::StoreWriter {
    stable: true,
    cells: StoreCells::URL,
};

/// The Pages Router's `useRouter()` (`next/router`, `next/compat/router`).
/// Its methods are new closures on every router snapshot:
/// `makePublicRouterInstance` wraps each of `coreMethodFields` in a fresh
/// function (next 14.2.5 `client/router.js:81-88,172-179`; 16.2.12
/// `:81-88,173-180`), and `AppContainer` calls it on every render (`client/index.js:238`,
/// 16.2.12 `:222`). So they navigate and promise no identity (#299).
///
/// `forward` and `refresh` are not members of that instance (they read
/// `undefined`, which never changes): they keep the reading the shared table
/// gave them before the two routers were told apart, so nothing it found is
/// lost.
const NEXT_PAGES_ROUTER_MEMBERS: &[(&str, SummaryValue)] = &[
    ("push", URL_WRITER),
    ("replace", URL_WRITER),
    ("reload", URL_WRITER),
    ("back", URL_WRITER),
    ("prefetch", URL_WRITER),
    ("beforePopState", URL_WRITER),
    ("forward", URL_STABLE_WRITER),
    ("refresh", SummaryValue::StableRef),
];

/// react-router's `useSearchParams()` → `[searchParams, setSearchParams]`, a
/// tuple contract keyed by position like jotai's (#37): the value moves on
/// navigation only, the setter navigates (#161).
const REACT_ROUTER_SEARCH_PARAMS: &[(&str, SummaryValue)] = &[
    ("0", SummaryValue::Held(StoreCells::URL)),
    // Memoized on the current params: no identity promised.
    ("1", URL_WRITER),
];

/// `@mantine/form`'s `useForm()`. One entry, and it is a timing claim, not a
/// stability one: `onSubmit` is built as `(handler) => (event) => …`, a fresh
/// arrow on every render, so the wrapper is `stable: false`.
///
/// Nothing else is listed, and nothing else should be: mantine's members are
/// `useCallback`s over deps that are not themselves stable — `setValues` over
/// `[onValuesChange]` (a user callback, usually an inline arrow), `getValues`
/// over `[refValues.current]` — which is not a documented identity guarantee.
/// Unlisted members stay ⊤, the honest answer. The context hooks
/// `createFormContext()` builds are user-named and cannot be keyed here at all.
const MANTINE_FORM_MEMBERS: &[(&str, SummaryValue)] =
    &[("onSubmit", SummaryValue::Wrapper { stable: false })];

/// jotai's `useAtom(atom)` → `[value, setValue]`.
///
/// A **tuple** contract, keyed by position: array destructuring lowers to an
/// indexed read, so `"1"` names the setter slot the way `"setValue"` names a
/// member (#37). Position `0` is the atom's value and is deliberately absent —
/// changing is what an atom is for.
///
/// `useSetAtom` returns the setter directly and is a plain `StableRef` below;
/// `useAtomValue` returns the value and stays ⊤.
const JOTAI_ATOM_MEMBERS: &[(&str, SummaryValue)] = &[("1", SummaryValue::StableRef)];

/// SWR (2.4.2) `useSWR` and `useSWRImmutable`, which is `useSWR` with a
/// middleware (`dist/immutable/index.mjs:12`).
///
/// `data` and `error` are held (#296): they are the cache entry's, read
/// through `useSyncExternalStore` (`dist/index/index.mjs:273-281`), whose
/// snapshot keeps its reference until the entry is written
/// (`:207-266`); a revalidation keeps the cached reference when SWR's
/// `compare` (`dequal`, `config-context…mjs:487`) finds the answer equal
/// (`index.mjs:463`). The two exceptions are options: with the entry
/// empty, `data` is the `fallbackData` option or the configuration's
/// `fallback` (`index.mjs:185`, `:282`), and a `use` middleware may return
/// anything ([`SWR_UNHOLDING`]). The same lines read in 2.1.5
/// (`core/dist/index.mjs:30`, `:84-103`) and 2.2.4 (`:53`, `:107-129`,
/// `:151-155`). `isLoading` and `isValidating` are not held: they are
/// computed from the first mount at a render (`index.mjs:315-333`).
///
/// `mutate` is stable and writes the cache: `useSWR`'s is
/// `useCallback(… internalMutate(cache, keyRef.current, …), [])`
/// (`dist/index/index.mjs:523-527`, returned at `:671`). `internalMutate`
/// stores the value through the cache helper's setter, which calls every
/// subscriber of the key before it returns (`config-context…mjs:33-48`,
/// `:302-358`, `:414-421`); with no value it revalidates the key
/// (`:277-280`).
const SWR_MEMBERS: &[(&str, SummaryValue)] = &[
    ("data", SWR_HELD),
    ("error", SWR_HELD),
    ("mutate", SWR_STABLE_WRITER),
];

/// A member of SWR's cache entry: held until the cache is written.
const SWR_HELD: SummaryValue = SummaryValue::Held(StoreCells::SWR);
/// A writer of SWR's cache whose identity is not claimed.
const SWR_WRITER: SummaryValue = SummaryValue::StoreWriter {
    stable: false,
    cells: StoreCells::SWR,
};
/// A writer of SWR's cache the library promises stable.
const SWR_STABLE_WRITER: SummaryValue = SummaryValue::StoreWriter {
    stable: true,
    cells: StoreCells::SWR,
};

/// The options that make SWR's `data` computed at a render: the fallback
/// returned while the entry is empty, inline or from the configuration
/// (`dist/index/index.mjs:185`), and a middleware, which wraps the hook and
/// returns what it likes (`dist/_internal/index.mjs:75-91`, the
/// configuration's merged at `config-context…mjs:522-523`). The key comes
/// first and is never read as options (`dist/_internal/index.mjs:80`,
/// `normalize`).
const SWR_UNHOLDING: Unholding = Unholding {
    from: 1,
    keys: &["fallbackData", "fallback", "use"],
};

/// `useSWRConfig()`: the config's `mutate` is the cache's own
/// `internalMutate.bind(UNDEFINED, provider)`
/// (`dist/_internal/config-context-12s-fLme8m6q.mjs:398`), and `cache` is
/// the provider itself, whose `set` and `delete` change what every hook of
/// a key reads at its next render (`:414-421`).
const SWR_CONFIG_MEMBERS: &[(&str, SummaryValue)] =
    &[("mutate", SWR_STABLE_WRITER), ("cache", SWR_WRITER)];

/// SWR's `useSWRInfinite`: `mutate` and `setSize` write the cache, through
/// `useCallback`s over `[infiniteKey, cache]`, the key's identity
/// (`dist/infinite/index.mjs:245-280`, `:282-321`). `data` and `error` are
/// the getters of an inner `useSWR`'s (`:324-334`), held as its are.
const SWR_INFINITE_MEMBERS: &[(&str, SummaryValue)] = &[
    ("data", SWR_HELD),
    ("error", SWR_HELD),
    ("mutate", SWR_WRITER),
    ("setSize", SWR_WRITER),
];

/// SWR's `useSWRMutation`: `trigger` calls the cache's `mutate` on its key
/// (`dist/mutation/index.mjs:89-150`, the call at `:110`), and `trigger` and
/// `reset` set the hook's own state (`:106-108`, `:145`), which `data` and
/// `error` read (`:162-169`): held, moved by those two only.
const SWR_MUTATION_MEMBERS: &[(&str, SummaryValue)] = &[
    ("data", SWR_HELD),
    ("error", SWR_HELD),
    ("trigger", SWR_WRITER),
    ("reset", SWR_WRITER),
];

/// TanStack Query (query-core 5.99.0) `useQueryClient()`: the methods of
/// `QueryClient` that write the query or mutation cache
/// (`build/modern/queryClient.js`): `setQueryData` builds the query and
/// sets its data (`:93-104`), `setQueriesData` for each match (`:105-112`),
/// `removeQueries` (`:119-126`), `resetQueries` (`:127-141`),
/// `cancelQueries` (`:142-148`), `invalidateQueries` (`:149-165`),
/// `refetchQueries` (`:166-181`), the fetches (`:75-86`, `:182-205`),
/// `resumePausedMutations` (`:206-211`), `clear` (`:297-300`); the caches
/// it hands out, whose methods write them (`getQueryCache`,
/// `getMutationCache`, `:212-217`); the default options every query and
/// mutation reads, `select` and `placeholderData` among them
/// (`setDefaultOptions`, `setQueryDefaults`, `setMutationDefaults`,
/// `:221-245`, read at `:256-296`). A client reached otherwise than through
/// this hook (a module's, an argument) writes through the same method names
/// ([`crate::engine::store`]).
const TANSTACK_CLIENT_MEMBERS: &[(&str, SummaryValue)] = &[
    ("setQueryData", QUERY_WRITER),
    ("setQueriesData", QUERY_WRITER),
    ("removeQueries", QUERY_WRITER),
    ("resetQueries", QUERY_WRITER),
    ("cancelQueries", QUERY_WRITER),
    ("invalidateQueries", QUERY_WRITER),
    ("refetchQueries", QUERY_WRITER),
    ("ensureQueryData", QUERY_WRITER),
    ("ensureInfiniteQueryData", QUERY_WRITER),
    ("fetchQuery", QUERY_WRITER),
    ("prefetchQuery", QUERY_WRITER),
    ("fetchInfiniteQuery", QUERY_WRITER),
    ("prefetchInfiniteQuery", QUERY_WRITER),
    ("resumePausedMutations", QUERY_WRITER),
    ("clear", QUERY_WRITER),
    ("getQueryCache", QUERY_WRITER),
    ("getMutationCache", QUERY_WRITER),
    ("setDefaultOptions", QUERY_WRITER),
    ("setQueryDefaults", QUERY_WRITER),
    ("setMutationDefaults", QUERY_WRITER),
];

/// A TanStack query's result: `refetch` fetches the query again
/// (`build/modern/queryObserver.js:158`, in the result at `:336`).
///
/// `data` and `error` are held (#296): `createResult` builds a new result
/// object at each render, whose `data` and `error` are the query state's
/// (query-core 5.99.0 `build/modern/queryObserver.js:236-374`, read at
/// `:262-263`, put in the result at `:312-322`; 5.100.9 the same lines;
/// 5.32.1 `:224-333`, `:250`, `:266`), unless an option recomputes them
/// ([`TANSTACK_UNHOLDING`]). The query's state changes only through the
/// client's writes and its own fetches.
const TANSTACK_QUERY_MEMBERS: &[(&str, SummaryValue)] = &[
    ("data", QUERY_HELD),
    ("error", QUERY_HELD),
    ("refetch", QUERY_WRITER),
];

/// A member of a TanStack query's state: held until the client writes it.
const QUERY_HELD: SummaryValue = SummaryValue::Held(StoreCells::QUERY);
/// A writer of a TanStack client whose identity is not claimed: the member
/// read ⊤ before it was named a writer.
const QUERY_WRITER: SummaryValue = SummaryValue::StoreWriter {
    stable: false,
    cells: StoreCells::QUERY,
};

/// The options that make a query's `data` computed at a render: an inline
/// `select` runs again whenever its function is not the one the last
/// result used, and its result is kept only when structurally equal plain
/// data (5.99.0 `queryObserver.js:286-301`, `utils.js:107-187`); a
/// `placeholderData` that is not the last one's is taken anew
/// (`:265-285`). 5.32.1 reads them the same way (`:251-298`). Every
/// argument is read: the options first, and a client second, read as
/// options would be.
const TANSTACK_UNHOLDING: Unholding = Unholding {
    from: 0,
    keys: &["select", "placeholderData"],
};

/// An infinite query's result: `refetch`, and the page fetches
/// (`build/modern/infiniteQueryObserver.js:27-42`, in the result at `:54-55`).
/// It spreads the query's result (`:37-60` in 5.100.9), whose `data` and
/// `error` are held as [`TANSTACK_QUERY_MEMBERS`]'.
const TANSTACK_INFINITE_MEMBERS: &[(&str, SummaryValue)] = &[
    ("data", QUERY_HELD),
    ("error", QUERY_HELD),
    ("refetch", QUERY_WRITER),
    ("fetchNextPage", QUERY_WRITER),
    ("fetchPreviousPage", QUERY_WRITER),
];

/// `useMutation()`'s result: `mutate` and `mutateAsync` run the mutation
/// (react-query 5.99.0 `build/modern/useMutation.js:31-40`), `reset` clears
/// its state (query-core `build/modern/mutationObserver.js:50`, in the
/// result at `:72`). `data` and `error` are the mutation state's
/// (`mutationObserver.js:63-72`, read through `useSyncExternalStore` at
/// `useMutation.js:23-30`): held, moved by those writers and by the
/// mutation they start.
const TANSTACK_MUTATION_MEMBERS: &[(&str, SummaryValue)] = &[
    ("data", QUERY_HELD),
    ("error", QUERY_HELD),
    ("mutate", QUERY_WRITER),
    ("mutateAsync", QUERY_WRITER),
    ("reset", QUERY_WRITER),
];

/// The hooks that subscribe their component to their library's store, so
/// that a write of it re-renders the component (#499). SWR 2.4.2: `useSWR`
/// reads the cache through `useSyncExternalStore` (`dist/index/index.mjs:273`),
/// and `useSWRImmutable`, `useSWRInfinite` and `useSWRMutation` are `useSWR`
/// with a middleware (`dist/immutable/index.mjs:12`,
/// `dist/infinite/index.mjs:108-173`, `dist/mutation/index.mjs:192`), the
/// last one's `trigger` setting its own state (`:106-108`). TanStack Query
/// 5.99.0: the queries through `useBaseQuery` (`build/modern/useBaseQuery.js:56-60`)
/// or `useQueries` (`useQueries.js:59-61`), `useMutation` (`useMutation.js:23-25`),
/// `useIsFetching` (`useIsFetching.js:10`), `useIsMutating` through
/// `useMutationState` (`useMutationState.js:7-12`, `:29`). jotai's
/// hooks wait for atoms to be cells (#512).
const STORE_HOOKS: &[(&str, StoreCells, &[&str])] = &[
    ("swr", StoreCells::SWR, &["useSWR"]),
    ("swr/immutable", StoreCells::SWR, &["useSWRImmutable"]),
    ("swr/infinite", StoreCells::SWR, &["useSWRInfinite"]),
    ("swr/mutation", StoreCells::SWR, &["useSWRMutation"]),
    (
        "@tanstack/react-query",
        StoreCells::QUERY,
        &[
            "useQuery",
            "useSuspenseQuery",
            "useInfiniteQuery",
            "useSuspenseInfiniteQuery",
            "useQueries",
            "useSuspenseQueries",
            "useMutation",
            "useIsFetching",
            "useIsMutating",
        ],
    ),
];

// ── Known library hook lists ──────────────────────────────────────────────────

const TANSTACK_HOOKS: &[&str] = &[
    "useQuery",
    "useMutation",
    "useInfiniteQuery",
    "useSuspenseQuery",
    "useSuspenseInfiniteQuery",
    "useQueries",
    "useSuspenseQueries",
    "useQueryClient",
    "useIsFetching",
    "useIsMutating",
    "usePrefetchQuery",
    "usePrefetchInfiniteQuery",
    "useQueryErrorResetBoundary",
];

const REACT_ROUTER_HOOKS: &[&str] = &[
    "useNavigate",
    "useParams",
    "useLocation",
    "useSearchParams",
    "useMatch",
    "useRouteError",
    "useActionData",
    "useLoaderData",
    "useNavigation",
    "useResolvedPath",
    "useHref",
    "useOutlet",
    "useOutletContext",
    "useRoutes",
    "useBlocker",
    "useFetcher",
    "useFetchers",
    "useFormAction",
    "useSubmit",
    "useRevalidator",
    "useRouteLoaderData",
    "useMatches",
    "useNavigationType",
    "useBeforeUnload",
];

/// `use-debounce`. Known, not modelled — see the note at the registration.
const USE_DEBOUNCE_HOOKS: &[&str] = &[
    "useDebouncedCallback",
    "useDebounce",
    "useThrottledCallback",
];

/// Next.js App Router hooks (`next/navigation`). All client-only; all opaque
/// to the engine except `usePathname`, refined above.
const NEXT_NAVIGATION_HOOKS: &[&str] = &[
    "useRouter",
    "usePathname",
    "useSearchParams",
    "useParams",
    "useSelectedLayoutSegment",
    "useSelectedLayoutSegments",
    "useServerInsertedHTML",
    "useLinkStatus",
];

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_registry_contains_nothing() {
        let r = SummaryRegistry::new();
        assert!(!r.contains("useQuery", None));
        assert!(r.get("useQuery", None).is_none());
    }

    #[test]
    fn register_unscoped_and_get() {
        struct Fixed;
        impl HookSummary for Fixed {
            fn name(&self) -> &str {
                "useFixed"
            }
            fn summarize(&self, _: &[StateValue]) -> StateValue {
                StateValue::null()
            }
        }
        let mut r = SummaryRegistry::new();
        r.register(Box::new(Fixed));
        // Unscoped entry matches any import source.
        assert!(r.contains("useFixed", None));
        assert!(r.contains("useFixed", Some("some-package")));
        let s = r.get("useFixed", None).unwrap();
        assert_eq!(s.summarize(&[]), StateValue::null());
    }

    #[test]
    fn register_for_package_only_matches_that_package() {
        struct Fixed;
        impl HookSummary for Fixed {
            fn name(&self) -> &str {
                "useData"
            }
        }
        let mut r = SummaryRegistry::new();
        r.register_for_package("my-lib", Box::new(Fixed));
        assert!(r.contains("useData", Some("my-lib")));
        assert!(!r.contains("useData", Some("other-lib")));
        assert!(!r.contains("useData", None));
    }

    #[test]
    fn scoped_takes_priority_over_unscoped() {
        struct Scoped;
        impl HookSummary for Scoped {
            fn name(&self) -> &str {
                "useX"
            }
            fn summarize(&self, _: &[StateValue]) -> StateValue {
                StateValue::null()
            }
        }
        struct Unscoped;
        impl HookSummary for Unscoped {
            fn name(&self) -> &str {
                "useX"
            }
            fn summarize(&self, _: &[StateValue]) -> StateValue {
                StateValue::top()
            }
        }
        let mut r = SummaryRegistry::new();
        r.register_for_package("pkg", Box::new(Scoped));
        r.register(Box::new(Unscoped));
        assert_eq!(
            r.get("useX", Some("pkg")).unwrap().summarize(&[]),
            StateValue::null()
        );
        assert_eq!(
            r.get("useX", None).unwrap().summarize(&[]),
            StateValue::top()
        );
    }

    #[test]
    fn default_summarize_returns_top() {
        let mut r = SummaryRegistry::new();
        r.register_many_for_package("my-pkg", &["useTopHook"]);
        let s = r.get("useTopHook", Some("my-pkg")).unwrap();
        assert_eq!(s.summarize(&[]), StateValue::top());
    }

    #[test]
    fn common_tanstack_hooks_registered() {
        let r = SummaryRegistry::new_with_common();
        for name in [
            "useQuery",
            "useMutation",
            "useInfiniteQuery",
            "useQueryClient",
        ] {
            assert!(
                r.contains(name, Some("@tanstack/react-query")),
                "missing TanStack hook: {name}"
            );
            // Must NOT match without correct package.
            assert!(
                !r.contains(name, Some("something-else")),
                "should not match wrong package: {name}"
            );
        }
    }

    #[test]
    fn common_router_hooks_registered() {
        let r = SummaryRegistry::new_with_common();
        for name in ["useNavigate", "useParams", "useLocation", "useSearchParams"] {
            assert!(
                r.contains(name, Some("react-router-dom"))
                    || r.contains(name, Some("react-router")),
                "missing React Router hook: {name}"
            );
        }
    }

    #[test]
    fn common_next_hooks_registered() {
        let r = SummaryRegistry::new_with_common();
        for name in ["useRouter", "useSearchParams", "useParams", "usePathname"] {
            assert!(
                r.contains(name, Some("next/navigation")),
                "missing Next hook: {name}"
            );
        }
        assert!(r.contains("useRouter", Some("next/router")));
        // Package-scoped: a same-named hook from elsewhere must not match.
        assert!(!r.contains("useSearchParams", Some("my-own-lib")));
    }

    /// What the URL decides is held; the navigators are what moves it.
    #[test]
    fn router_hooks_are_held_and_their_navigators_are_not() {
        let r = SummaryRegistry::new_with_common();
        for name in ["usePathname", "useSearchParams", "useParams"] {
            let s = r.get(name, Some("next/navigation")).unwrap();
            assert_eq!(
                s.held_across_updates(),
                StoreCells::URL,
                "{name} moves only on navigation"
            );
            assert!(s.writer().is_none());
        }
        let nav = r.get("useNavigate", Some("react-router-dom")).unwrap();
        assert_eq!(nav.writer(), Some(URL_WRITER));
        assert!(nav.held_across_updates().is_empty());
        let sp = r.get("useSearchParams", Some("react-router-dom")).unwrap();
        assert!(
            sp.members()
                .iter()
                .any(|(k, v)| k == &"1" && matches!(v, SummaryValue::StoreWriter { .. })),
            "the setter of the tuple navigates"
        );
    }

    /// A library's mutators write its store (#499), and each keeps the
    /// identity claim it had: SWR's `mutate` stays stable, the members that
    /// read ⊤ claim nothing.
    #[test]
    fn library_mutators_are_store_writers() {
        let r = SummaryRegistry::new_with_common();
        let member = |pkg: &str, hook: &str, name: &str| {
            r.get(hook, Some(pkg))
                .unwrap()
                .members()
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.clone())
        };
        let stable = Some(SWR_STABLE_WRITER);
        let unclaimed = Some(SWR_WRITER);
        for hook in ["useSWR", "useSWRConfig"] {
            assert_eq!(member("swr", hook, "mutate"), stable, "{hook}");
        }
        assert_eq!(member("swr", "useSWRConfig", "cache"), unclaimed);
        assert_eq!(member("swr/immutable", "useSWRImmutable", "mutate"), stable);
        assert_eq!(
            member("swr/infinite", "useSWRInfinite", "setSize"),
            unclaimed
        );
        assert_eq!(
            member("swr/mutation", "useSWRMutation", "trigger"),
            unclaimed
        );
        let tq = "@tanstack/react-query";
        let unclaimed = Some(QUERY_WRITER);
        for name in [
            "setQueryData",
            "setQueriesData",
            "invalidateQueries",
            "refetchQueries",
            "resetQueries",
            "removeQueries",
            "clear",
        ] {
            assert_eq!(member(tq, "useQueryClient", name), unclaimed, "{name}");
        }
        assert_eq!(member(tq, "useQueryClient", "getQueryData"), None);
        assert_eq!(member(tq, "useQuery", "refetch"), unclaimed);
        assert_eq!(member(tq, "useInfiniteQuery", "fetchNextPage"), unclaimed);
        for name in ["mutate", "mutateAsync"] {
            assert_eq!(member(tq, "useMutation", name), unclaimed, "{name}");
        }
    }

    /// jotai's setters and `useStore` are plain known hooks, and redux's
    /// `useDispatch` is not registered: neither writes a store until atoms
    /// are cells (#512), so their setters keep only the identity claim they
    /// had.
    #[test]
    fn jotai_and_redux_store_writers_are_not_claimed_yet() {
        let r = SummaryRegistry::new_with_common();
        let atom = r.get("useAtom", Some("jotai")).unwrap();
        assert_eq!(atom.members(), &[("1", SummaryValue::StableRef)]);
        assert!(atom.writer().is_none());
        for hook in ["useSetAtom", "useAtomValue", "useStore"] {
            assert!(r.get(hook, Some("jotai")).unwrap().writer().is_none());
        }
        assert!(r.get("useDispatch", Some("react-redux")).is_none());
    }

    /// The hooks that read a library's store subscribe their component to
    /// it, and keep their own reading; a hook that only hands out the store
    /// or its writers does not.
    #[test]
    fn store_hooks_subscribe_their_component() {
        let r = SummaryRegistry::new_with_common();
        let tq = "@tanstack/react-query";
        for (pkg, hook) in [
            ("swr", "useSWR"),
            ("swr/infinite", "useSWRInfinite"),
            (tq, "useQuery"),
            (tq, "useMutation"),
            (tq, "useIsFetching"),
        ] {
            let cells = match pkg == tq {
                true => StoreCells::QUERY,
                false => StoreCells::SWR,
            };
            assert_eq!(
                r.get(hook, Some(pkg)).unwrap().reads_store(),
                cells,
                "{hook}"
            );
        }
        for (pkg, hook) in [
            ("swr", "useSWRConfig"),
            (tq, "useQueryClient"),
            ("jotai", "useAtom"),
            ("jotai", "useAtomValue"),
            ("jotai", "useSetAtom"),
            ("jotai", "useStore"),
        ] {
            assert!(
                r.get(hook, Some(pkg)).unwrap().reads_store().is_empty(),
                "{hook}"
            );
        }
        let swr = r.get("useSWR", Some("swr")).unwrap();
        assert_eq!(swr.name(), "useSWR");
        assert_eq!(swr.members(), SWR_MEMBERS);
        assert_eq!(swr.unholding_options(), Some(SWR_UNHOLDING));
        assert_eq!(swr.configured_by(), Some(("swr", "SWRConfig")));
    }

    /// A cache library's `data` and `error` are held, and only those (#296):
    /// the status flags SWR computes from the first mount, the whole result
    /// object and a store writer are not.
    #[test]
    fn cache_libraries_hold_data_and_error() {
        let r = SummaryRegistry::new_with_common();
        let tq = "@tanstack/react-query";
        for (pkg, hook) in [
            ("swr", "useSWR"),
            ("swr/immutable", "useSWRImmutable"),
            ("swr/infinite", "useSWRInfinite"),
            ("swr/mutation", "useSWRMutation"),
            (tq, "useQuery"),
            (tq, "useSuspenseQuery"),
            (tq, "useInfiniteQuery"),
            (tq, "useSuspenseInfiniteQuery"),
            (tq, "useMutation"),
        ] {
            let s = r.get(hook, Some(pkg)).unwrap();
            let held: Vec<&str> = s
                .members()
                .iter()
                .filter(|(_, v)| matches!(v, SummaryValue::Held(_)))
                .map(|(k, _)| *k)
                .collect();
            assert_eq!(held, ["data", "error"], "{hook}");
            assert!(
                s.held_across_updates().is_empty(),
                "{hook}: the container is not"
            );
        }
        let query = r.get("useQuery", Some(tq)).unwrap();
        assert_eq!(
            query.unholding_options().map(|u| u.keys),
            Some(&["select", "placeholderData"][..])
        );
        assert_eq!(
            r.get("useMutation", Some(tq)).unwrap().unholding_options(),
            None
        );
        assert_eq!(
            r.get("useSWRMutation", Some("swr/mutation"))
                .unwrap()
                .members()
                .iter()
                .find(|(k, _)| *k == "reset")
                .map(|(_, v)| v.clone()),
            Some(SWR_WRITER)
        );
        for (pkg, name) in [(tq, "QueryClient"), ("@tanstack/query-core", "QueryClient")] {
            assert_eq!(r.export(pkg, name), Some(&QUERY_WRITER), "{pkg}");
        }
    }

    /// `useSelectedLayoutSegments` builds a new array at each call: known,
    /// never held (#299). Its singular sibling returns a string and stays.
    #[test]
    fn selected_layout_segments_is_known_and_not_held() {
        let r = SummaryRegistry::new_with_common();
        let s = r
            .get("useSelectedLayoutSegments", Some("next/navigation"))
            .unwrap();
        assert!(s.held_across_updates().is_empty());
        assert!(s.members().is_empty());
        assert_eq!(s.summarize(&[]), StateValue::top());
        let one = r
            .get("useSelectedLayoutSegment", Some("next/navigation"))
            .unwrap();
        assert_eq!(one.held_across_updates(), StoreCells::URL);
    }

    /// The pages router's methods are new closures per router snapshot; the
    /// app router's stay stable (#299).
    #[test]
    fn pages_router_methods_navigate_and_promise_no_identity() {
        let r = SummaryRegistry::new_with_common();
        let member = |pkg: &str, name: &str| {
            r.get("useRouter", Some(pkg))
                .unwrap()
                .members()
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.clone())
        };
        for pkg in ["next/router", "next/compat/router"] {
            for name in [
                "push",
                "replace",
                "reload",
                "back",
                "prefetch",
                "beforePopState",
            ] {
                assert_eq!(member(pkg, name), Some(URL_WRITER), "{pkg} {name}");
            }
        }
        for name in ["push", "replace", "back", "forward"] {
            assert_eq!(
                member("next/navigation", name),
                Some(URL_STABLE_WRITER),
                "app router {name}"
            );
        }
    }

    #[test]
    fn use_context_stays_unknown_on_purpose() {
        // The engine has no model for it, and the `analysis-limit` Info that
        // says so is the largest signal in the corpora — registering a ⊤
        // summary would silence it (#28).
        let r = SummaryRegistry::new_with_common();
        assert!(!r.contains("useContext", Some("react")));
    }

    /// React's `useId` returns a string (#27, #428).
    #[test]
    fn use_id_is_a_string() {
        let r = SummaryRegistry::new_with_common();
        let summary = r.get("useId", Some("react")).expect("useId");
        assert_eq!(summary.summarize(&[]), StateValue::str_top());
        assert!(!r.contains("useId", Some("preact")));
    }

    #[test]
    fn unknown_hook_not_in_common() {
        let r = SummaryRegistry::new_with_common();
        assert!(!r.contains("useMyCustomHook", None));
        assert!(!r.contains("useMyCustomHook", Some("@tanstack/react-query")));
    }
}
