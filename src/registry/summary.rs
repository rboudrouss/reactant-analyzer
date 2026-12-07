use std::collections::HashMap;

use crate::domains::{AbstractDomain, StateValue};
use crate::ir::expr::SummaryValue;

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
    /// it holds still across that loop (#161). Read before
    /// [`Self::members`] and [`Self::summarize`].
    fn held_across_updates(&self) -> bool {
        false
    }

    /// The result is a function whose call writes the store (ADR-046), a
    /// navigation (`useNavigate()`): a call through it inside a body the loop
    /// can run moves everything the URL decides (#161). `Some` holds the
    /// result's identity claim ([`SummaryValue::StoreWriter`]). Read before
    /// [`Self::members`] and [`Self::summarize`].
    fn writer(&self) -> Option<bool> {
        None
    }

    /// The hook subscribes its component to the store (ADR-046): a write of
    /// the store re-renders the component, which hands its children new
    /// props, whatever its result reads as.
    fn reads_store(&self) -> bool {
        false
    }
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
}

impl SummaryRegistry {
    pub fn new() -> Self {
        SummaryRegistry {
            summaries: HashMap::new(),
            exports: HashMap::new(),
        }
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
            r.register_for_package("next/navigation", Box::new(HeldSummary(name)));
        }
        for pkg in ["react-router-dom", "react-router"] {
            for name in ["useParams", "useLocation", "useMatch"] {
                r.register_for_package(pkg, Box::new(HeldSummary(name)));
            }
            // `[searchParams, setSearchParams]`: the value moves on navigation
            // only, and the setter is how a body navigates.
            r.register_for_package(
                pkg,
                Box::new(ShapeSummary("useSearchParams", REACT_ROUTER_SEARCH_PARAMS)),
            );
            // Identity unpromised: react-router's `navigate` changes with the
            // location outside a data router.
            r.register_for_package(pkg, Box::new(WriterSummary("useNavigate", false)));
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
        for (pkg, hook) in [
            ("swr", "useSWR"),
            ("swr", "useSWRConfig"),
            ("swr/immutable", "useSWRImmutable"),
        ] {
            r.register_for_package(pkg, Box::new(ShapeSummary(hook, SWR_MEMBERS)));
        }
        // The package's own `mutate` is the default cache's
        // `internalMutate` bound to it (`config-context…mjs:398`, `:488`,
        // exported from `dist/index/index.mjs:4`).
        r.register_export("swr", "mutate", SummaryValue::StoreWriter { stable: true });
        r.register_for_package(
            "swr/infinite",
            Box::new(ShapeSummary("useSWRInfinite", SWR_INFINITE_MEMBERS)),
        );
        r.register_for_package(
            "swr/mutation",
            Box::new(ShapeSummary("useSWRMutation", SWR_MUTATION_MEMBERS)),
        );
        r.register_for_package(
            "@tanstack/react-query",
            Box::new(ShapeSummary("useQueryClient", TANSTACK_CLIENT_MEMBERS)),
        );
        for hook in ["useQuery", "useSuspenseQuery"] {
            r.register_for_package(
                "@tanstack/react-query",
                Box::new(ShapeSummary(hook, TANSTACK_QUERY_MEMBERS)),
            );
        }
        for hook in ["useInfiniteQuery", "useSuspenseInfiniteQuery"] {
            r.register_for_package(
                "@tanstack/react-query",
                Box::new(ShapeSummary(hook, TANSTACK_INFINITE_MEMBERS)),
            );
        }
        r.register_for_package(
            "@tanstack/react-query",
            Box::new(ShapeSummary("useMutation", TANSTACK_MUTATION_MEMBERS)),
        );
        // react-redux 9.2.0 `dist/react-redux.mjs:942-954`: `useDispatch()`
        // returns `store.dispatch`, whose identity is the store's, a prop of
        // `<Provider>`.
        r.register_for_package("react-redux", Box::new(WriterSummary("useDispatch", false)));
        r.register_for_package(
            "@mantine/form",
            Box::new(ShapeSummary("useForm", MANTINE_FORM_MEMBERS)),
        );
        // jotai. The setter slot of `useAtom`'s tuple, and the setter
        // `useSetAtom` returns outright — both documented stable for the
        // lifetime of the atom, which is why jotai's own docs omit them from
        // deps arrays. `useAtomValue` is the value and gets no claim. Both
        // setters write the atom's store: jotai 2.11.0 `esm/react.mjs:137-158`,
        // `useSetAtom` calls `store.set(atom, …)` and `useAtom` returns it
        // second.
        r.register_for_package(
            "jotai",
            Box::new(ShapeSummary("useAtom", JOTAI_ATOM_MEMBERS)),
        );
        r.register_for_package("jotai", Box::new(WriterSummary("useSetAtom", true)));
        r.register_many_for_package("jotai", &["useAtomValue"]);
        r.register_for_package(
            "jotai",
            Box::new(ShapeSummary("useStore", JOTAI_STORE_MEMBERS)),
        );
        // Known, and nothing more. `useDebouncedCallback` is documented to
        // return a memoized callback, but the corpus offers one site to check
        // it against — not enough to write down a stability claim, and a claim
        // is the direction that loses findings. Registering it as ⊤ records
        // only that the hook is *known*, which is what separates a deliberate
        // imprecision from `analysis-limit/unknown-hook`.
        r.register_many_for_package("use-debounce", USE_DEBOUNCE_HOOKS);
        for (pkg, hooks) in STORE_HOOKS {
            for &hook in *hooks {
                r.subscribe(pkg, hook);
            }
        }
        r
    }

    /// Mark the registered hook `name` of `package` as subscribing its
    /// component to the store ([`HookSummary::reads_store`]).
    fn subscribe(&mut self, package: &str, name: &str) {
        let key = (Some(package.to_string()), name.to_string());
        let inner = self
            .summaries
            .remove(&key)
            .expect("a store hook is registered before it subscribes");
        self.summaries.insert(key, Box::new(Subscribed(inner)));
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

/// A hook whose return is ⊤ and moves only on navigation (#161).
struct HeldSummary(&'static str);

impl HookSummary for HeldSummary {
    fn name(&self) -> &str {
        self.0
    }
    fn held_across_updates(&self) -> bool {
        true
    }
}

/// A hook whose return is a function whose call writes the store (#161),
/// with its identity claim.
struct WriterSummary(&'static str, bool);

impl HookSummary for WriterSummary {
    fn name(&self) -> &str {
        self.0
    }
    fn writer(&self) -> Option<bool> {
        Some(self.1)
    }
}

/// A hook that subscribes its component to the store, read as `inner` says
/// otherwise.
struct Subscribed(Box<dyn HookSummary>);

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
    fn held_across_updates(&self) -> bool {
        self.0.held_across_updates()
    }
    fn writer(&self) -> Option<bool> {
        self.0.writer()
    }
    fn reads_store(&self) -> bool {
        true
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
    ("push", SummaryValue::StoreWriter { stable: true }),
    ("replace", SummaryValue::StoreWriter { stable: true }),
    ("refresh", SummaryValue::StableRef),
    ("prefetch", SummaryValue::StableRef),
    ("back", SummaryValue::StoreWriter { stable: true }),
    ("forward", SummaryValue::StoreWriter { stable: true }),
];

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
    ("push", SummaryValue::StoreWriter { stable: false }),
    ("replace", SummaryValue::StoreWriter { stable: false }),
    ("reload", SummaryValue::StoreWriter { stable: false }),
    ("back", SummaryValue::StoreWriter { stable: false }),
    ("prefetch", SummaryValue::StoreWriter { stable: false }),
    (
        "beforePopState",
        SummaryValue::StoreWriter { stable: false },
    ),
    ("forward", SummaryValue::StoreWriter { stable: true }),
    ("refresh", SummaryValue::StableRef),
];

/// react-router's `useSearchParams()` → `[searchParams, setSearchParams]`, a
/// tuple contract keyed by position like jotai's (#37): the value moves on
/// navigation only, the setter navigates (#161).
const REACT_ROUTER_SEARCH_PARAMS: &[(&str, SummaryValue)] = &[
    ("0", SummaryValue::Held),
    // Memoized on the current params: no identity promised.
    ("1", SummaryValue::StoreWriter { stable: false }),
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
/// `useSetAtom` returns the setter directly and is a stable writer above;
/// `useAtomValue` returns the value and stays ⊤.
const JOTAI_ATOM_MEMBERS: &[(&str, SummaryValue)] =
    &[("1", SummaryValue::StoreWriter { stable: true })];

/// jotai's `useStore()`: the store of the nearest `Provider`, or the default
/// one (jotai 2.11.0 `esm/react.mjs:8-11`), whose `set` writes an atom
/// (`esm/vanilla.mjs:373-380`, `set: writeAtom` at `:479`).
const JOTAI_STORE_MEMBERS: &[(&str, SummaryValue)] = &[("set", WRITER)];

/// SWR (2.4.2) `useSWR`, `useSWRConfig`, `useSWRImmutable`. `data`, `error`
/// and `isLoading` are the whole point of the hook changing, so they stay ⊤.
/// `mutate` is stable and writes the cache: `useSWR`'s is
/// `useCallback(… internalMutate(cache, keyRef.current, …), [])`
/// (`dist/index/index.mjs:523-527`, returned at `:671`), the config's the
/// cache's own `internalMutate.bind(UNDEFINED, provider)`
/// (`dist/_internal/config-context-12s-fLme8m6q.mjs:398`), and
/// `useSWRImmutable` is `useSWR` with a middleware
/// (`dist/immutable/index.mjs:12`). `internalMutate` stores the value
/// through the cache helper's setter, which calls every subscriber of the
/// key before it returns (`config-context…mjs:33-48`, `:302-358`,
/// `:414-421`); with no value it revalidates the key (`:277-280`).
const SWR_MEMBERS: &[(&str, SummaryValue)] =
    &[("mutate", SummaryValue::StoreWriter { stable: true })];

/// A store writer whose identity is not claimed: the member read ⊤ before it
/// was named a writer.
const WRITER: SummaryValue = SummaryValue::StoreWriter { stable: false };

/// SWR's `useSWRInfinite`: `mutate` and `setSize` write the cache, through
/// `useCallback`s over `[infiniteKey, cache]`, the key's identity
/// (`dist/infinite/index.mjs:245-280`, `:282-321`).
const SWR_INFINITE_MEMBERS: &[(&str, SummaryValue)] = &[("mutate", WRITER), ("setSize", WRITER)];

/// SWR's `useSWRMutation`: `trigger` calls the cache's `mutate` on its key
/// (`dist/mutation/index.mjs:89-150`, the call at `:110`).
const SWR_MUTATION_MEMBERS: &[(&str, SummaryValue)] = &[("trigger", WRITER)];

/// TanStack Query (query-core 5.99.0) `useQueryClient()`: the methods of
/// `QueryClient` that write the query or mutation cache
/// (`build/modern/queryClient.js`): `setQueryData` builds the query and
/// sets its data (`:93-104`), `setQueriesData` for each match (`:105-112`),
/// `removeQueries` (`:119-126`), `resetQueries` (`:127-141`),
/// `cancelQueries` (`:142-148`), `invalidateQueries` (`:149-165`),
/// `refetchQueries` (`:166-181`), the fetches (`:75-86`, `:182-205`),
/// `resumePausedMutations` (`:206-211`), `clear` (`:297-300`).
const TANSTACK_CLIENT_MEMBERS: &[(&str, SummaryValue)] = &[
    ("setQueryData", WRITER),
    ("setQueriesData", WRITER),
    ("removeQueries", WRITER),
    ("resetQueries", WRITER),
    ("cancelQueries", WRITER),
    ("invalidateQueries", WRITER),
    ("refetchQueries", WRITER),
    ("ensureQueryData", WRITER),
    ("ensureInfiniteQueryData", WRITER),
    ("fetchQuery", WRITER),
    ("prefetchQuery", WRITER),
    ("fetchInfiniteQuery", WRITER),
    ("prefetchInfiniteQuery", WRITER),
    ("resumePausedMutations", WRITER),
    ("clear", WRITER),
];

/// A TanStack query's result: `refetch` fetches the query again
/// (`build/modern/queryObserver.js:158`, in the result at `:336`).
const TANSTACK_QUERY_MEMBERS: &[(&str, SummaryValue)] = &[("refetch", WRITER)];

/// An infinite query's result: `refetch`, and the page fetches
/// (`build/modern/infiniteQueryObserver.js:27-42`, in the result at `:54-55`).
const TANSTACK_INFINITE_MEMBERS: &[(&str, SummaryValue)] = &[
    ("refetch", WRITER),
    ("fetchNextPage", WRITER),
    ("fetchPreviousPage", WRITER),
];

/// `useMutation()`'s result: `mutate` and `mutateAsync` run the mutation
/// (react-query 5.99.0 `build/modern/useMutation.js:31-40`), `reset` clears
/// its state (query-core `build/modern/mutationObserver.js:50`, in the
/// result at `:72`).
const TANSTACK_MUTATION_MEMBERS: &[(&str, SummaryValue)] = &[
    ("mutate", WRITER),
    ("mutateAsync", WRITER),
    ("reset", WRITER),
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
/// `useMutationState` (`useMutationState.js:7-12`, `:29`). jotai 2.11.0:
/// `useAtomValue` re-renders on `store.sub` (`esm/react.mjs:95-136`), and
/// `useAtom` calls it (`:151-156`).
const STORE_HOOKS: &[(&str, &[&str])] = &[
    ("swr", &["useSWR"]),
    ("swr/immutable", &["useSWRImmutable"]),
    ("swr/infinite", &["useSWRInfinite"]),
    ("swr/mutation", &["useSWRMutation"]),
    (
        "@tanstack/react-query",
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
    ("jotai", &["useAtom", "useAtomValue"]),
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
            assert!(s.held_across_updates(), "{name} moves only on navigation");
            assert!(s.writer().is_none());
        }
        let nav = r.get("useNavigate", Some("react-router-dom")).unwrap();
        assert_eq!(nav.writer(), Some(false));
        assert!(!nav.held_across_updates());
        let sp = r.get("useSearchParams", Some("react-router-dom")).unwrap();
        assert!(
            sp.members()
                .iter()
                .any(|(k, v)| k == &"1" && matches!(v, SummaryValue::StoreWriter { .. })),
            "the setter of the tuple navigates"
        );
    }

    /// A library's mutators write its store (#499), and each keeps the
    /// identity claim it had: SWR's `mutate` and jotai's setters stay
    /// stable, the members that read ⊤ claim nothing.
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
        let stable = Some(SummaryValue::StoreWriter { stable: true });
        let unclaimed = Some(SummaryValue::StoreWriter { stable: false });
        for hook in ["useSWR", "useSWRConfig"] {
            assert_eq!(member("swr", hook, "mutate"), stable, "{hook}");
        }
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
        assert_eq!(member("jotai", "useAtom", "1"), stable);
        assert_eq!(member("jotai", "useStore", "set"), unclaimed);
        assert_eq!(
            r.get("useSetAtom", Some("jotai")).unwrap().writer(),
            Some(true)
        );
        assert_eq!(
            r.get("useDispatch", Some("react-redux")).unwrap().writer(),
            Some(false)
        );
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
            ("jotai", "useAtom"),
            ("jotai", "useAtomValue"),
        ] {
            assert!(r.get(hook, Some(pkg)).unwrap().reads_store(), "{hook}");
        }
        for (pkg, hook) in [
            ("swr", "useSWRConfig"),
            (tq, "useQueryClient"),
            ("jotai", "useSetAtom"),
            ("jotai", "useStore"),
            ("react-redux", "useDispatch"),
        ] {
            assert!(!r.get(hook, Some(pkg)).unwrap().reads_store(), "{hook}");
        }
        let swr = r.get("useSWR", Some("swr")).unwrap();
        assert_eq!(swr.name(), "useSWR");
        assert_eq!(
            swr.members(),
            &[("mutate", SummaryValue::StoreWriter { stable: true })]
        );
    }

    /// `useSelectedLayoutSegments` builds a new array at each call: known,
    /// never held (#299). Its singular sibling returns a string and stays.
    #[test]
    fn selected_layout_segments_is_known_and_not_held() {
        let r = SummaryRegistry::new_with_common();
        let s = r
            .get("useSelectedLayoutSegments", Some("next/navigation"))
            .unwrap();
        assert!(!s.held_across_updates());
        assert!(s.members().is_empty());
        assert_eq!(s.summarize(&[]), StateValue::top());
        let one = r
            .get("useSelectedLayoutSegment", Some("next/navigation"))
            .unwrap();
        assert!(one.held_across_updates());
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
                assert_eq!(
                    member(pkg, name),
                    Some(SummaryValue::StoreWriter { stable: false }),
                    "{pkg} {name}"
                );
            }
        }
        for name in ["push", "replace", "back", "forward"] {
            assert_eq!(
                member("next/navigation", name),
                Some(SummaryValue::StoreWriter { stable: true }),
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
