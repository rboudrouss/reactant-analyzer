# Changelog

Notable changes to reactant-analyzer, newest first. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow
[Semantic Versioning](https://semver.org/). Releases up to 0.7.0 are described
in the [GitHub releases](https://github.com/rboudrouss/reactant-analyzer/releases).

## [Unreleased]

### Soundness: the false-negative campaign (#225)

One mechanism per issue, each in the engine, the domain or the lowering, shared
by every rule. Measured by the concrete oracle (ADR-043): 1000-program fuzz
seeds go from 24 and 22 false negatives to 0 on every seed run, with no Error
on a program React settles; 323 oracle cases, none a known false negative.
On 200 seeds never run before (1,000 programs each), the same binary has 16
false negatives (0.08 per 1,000) and 6 Errors on programs React settles
(`docs/campaign/unseen-seeds-2026-11-24.md`). After the #300–#396 stack, 200
further fresh seeds give 12 false negatives (0.06 per 1,000) and 1 such Error,
against 1,685 and 2,391 for the #225 binary on the same programs; the open
shapes are known oracle cases (`docs/campaign/fresh-seeds-2026-11-25.md`).

- **Effects and their re-runs.** One re-run class per effect, read by every
  loop rule: a fresh dependency re-runs the effect like no deps array, an
  opaque deps argument or a ref's contents only may. A dependency computed
  from a slot (`[!on]`), read from an opaque hook's result, a context value or
  a rest binding, or reached through an unpinned call is a possible re-run.
- **Certificates are must facts.** `Change::Never`, the exact trigger bit and
  the guard proofs read one must-alias table; `0` and `-0` are two values;
  a cleanup, deferred or handler write sees an older render.
- **Closures and the heap.** Every literal is a heap object, closures capture
  variables, not values; a closure handed to code the analysis does not see
  (an unknown callee, an unresolved child, a non-inlined hook, a ref) runs
  once per round with unknown arguments, so the state store over-approximates
  every write of the program. A setter handed to a callee is a write.
- **Custom hooks.** A hook's returned setters are setters at the call site,
  whether the result is a literal, a memo, a ternary or a raw `useState` pair;
  a hook call resolves through its own import and re-export chain only.
- **Components.** One component tree in the loop proofs, a props node per
  component, per-call-site facts (one level up through a forwarding parent),
  a child's heap effects flowing back to the parent.
- **Loops.** A counter loop (`setN(n + 1)` with no settling guard) is an
  Error, proven like a fresh-reference loop by a must self-edge of the churn
  graph; a `useMemo` body's write is a render-phase write; a program that
  dispatches its own events runs the listeners it registers.
- **Tier A packs.** A finding's level is the meet of its guards in
  three-valued logic: an Error needs every conjunct proven.

### Added

- `--per-component`: one row per component for a finding inside a shared hook
  (the previous output).
- Import resolution: jsconfig and tsconfig `paths` per nested project root,
  monorepo workspace packages resolved to their source, default re-exports.
- Summaries: React's `useEffectEvent`, a callback timing table for common
  libraries (`useDebouncedCallback`, `useSWR`, `useMutation`, `useAction`,
  react-hook-form's `register`, `react-dropzone`).
- `REACTANT_PROFILE=1` prints on stderr where the time goes: per phase, per
  kind of analysis, the heaviest components and call sites, and a live line
  every 30 s; the corpus workflow runs with it.
- This changelog.
- Assumptions are configuration ([#336](https://github.com/rboudrouss/reactant-analyzer/issues/336),
  ADR-048): `reactant.config.json`'s `assumptions` section and `--assume <name>` declare a statement
  about your program the analysis takes as true, off by default; the human output prints `1 assumption
  in force: …` next to the summary and the JSON document gains an always-present `assumptions` array
  (names). First member, `plainObjectsRunNoAccessor`: no accessor sits on `Object.prototype` and no
  prototype is set on a props or ref object, which recovers the findings a polyfill's variable-named
  getter hides, at the price of the loop through a getter on `Object.prototype`.
- Second assumption, `foreignRealmFiles`
  ([#379](https://github.com/rboudrouss/reactant-analyzer/issues/379),
  [#377](https://github.com/rboudrouss/reactant-analyzer/issues/377)): a list of globs, in the config
  (`"assumptions": { "foreignRealmFiles": ["**/polyfills/**", "apps/server/**"] }`) or
  `--assume foreignRealmFiles=<glob>` (repeatable, adds to the config), naming the files that do not
  share a JavaScript realm with the app. The accessors they install no longer make a read in the other
  files a possible call; the declared files are still analysed and reported, and their own reads still
  see every accessor of the program. The output states the globs (`N assumptions in force: …`, and
  `assumption_values` in the JSON, present only when a valued assumption is).
- Third assumption, `packagePropsRunOnEvents`
  ([#394](https://github.com/rboudrouss/reactant-analyzer/issues/394), ADR-048), off by default:
  `"assumptions": { "packagePropsRunOnEvents": true }` (`false` turns it off) or
  `--assume packagePropsRunOnEvents`. A package's component calls a function it receives as a named
  prop only from an event handler: such a prop's setter or closure is read as a host `onClick`'s
  (no hand-over row, no loop step through it; a dispatch the program fires still runs it). `ref`,
  `key`, `children`, a spread, a function held in an object or array prop, package functions' and
  hooks' arguments are not covered. Its price is every loop through a package that calls such a
  prop from an effect or while it renders (vaul's uncontrolled `Drawer.Root`, React's `Profiler`);
  the oracle cases that state `assume=packagePropsRunOnEvents fn` are those (6 of 886). Measured on:
  rows shown dub 1,307 → 1,305, twenty 2,092 → 2,047, the 11 small repos and mantine 2,755 → 2,744;
  hidden hand-over rows dub 337 → 115, twenty 87 → 41, small repos 230 → 160. In a program that
  fires events itself, such a prop stays a listener its dispatches may reach.
- Fourth assumption, `programEventsMissPackageHandlers`
  ([#394](https://github.com/rboudrouss/reactant-analyzer/issues/394), ADR-048), off by default,
  switchable on its own (`"programEventsMissPackageHandlers": true` / `false`, or `--assume`): an
  event the program fires itself (`click()`, `focus()`, `requestSubmit()`, `dispatchEvent`) never
  runs a package component's function prop. With `packagePropsRunOnEvents`, such a prop is a handler
  of user events only and no dispatch of the program reaches it; alone it changes nothing, and the
  output says so. Its price: a layer that closes on a focus outside or an outside pointer event
  (radix's `DismissableLayer`) while the program moves the focus or clicks, and a package listening
  on an ancestor of an element the program clicks (2 of 888 oracle cases `tp` → `fn`). Measured with
  both declared: rows shown dub 1,307 → 1,288 (loop rows 244 → 228), twenty 2,092 → 2,092, the 11
  small repos and mantine 2,755 → 2,754. A write a covered closure hands to code the analysis does
  not follow is no longer claimed by a dispatch row and is shown on its own, so a program can show
  more rows with both than with the first alone (twenty 2,047 → 2,092).
- The default output says what `--info` would add: the human summary ends with "N setter(s) reached
  by package code the analysis does not see (M site(s)) and K other info finding(s) are not shown,
  rerun with --info to list them", and the JSON `summary` gains `hidden_infos`, the number of Info
  rows left out (0 under `--info`), and `hidden_hand_overs` / `hidden_hand_over_setters`, the
  hand-over rows among them and their setters (#394).

### Changed

- **A ref holds what the program writes into it** (#551). A member read through `useRef`'s object
  was also read as possibly anything, so `ref.current.look()` was reported as a possible call of
  every other function the object holds, a handle's `open()` included. A ref the program alone
  holds is now read as what the program stores there. One handed to code the analysis does not
  see (a host element, a package, an unresolved component, a context) stays open. Some loops
  through a ref are proven, and reported as Errors.
- **React's own hooks are analyzed** (#496): `useTransition`, `useDeferredValue`,
  `useSyncExternalStore`, `useActionState`, `useOptimistic`, `useImperativeHandle`,
  `useDebugValue`, and react-dom's `useFormState` and `useFormStatus` run as React runs them, and
  `useContext` is no longer reported as an unknown hook. Their state, pending flags and functions
  are values React holds, what they are given runs where React calls it, and loops through them
  are reported: `startTransition` or an action called after every commit, a `getSnapshot` that
  may return an object it builds (`cache.get(id) ?? {}`), `useImperativeHandle` with no deps. A component whose only limit was one
  of them gets its passing checks back; `useSyncExternalStore` keeps an `analysis-limit` Info,
  since the program's writes of its store are not followed.
- **A cache library's value moves when its store is written, not at any render** (#296): SWR's
  `data` and `error` (`useSWR`, `useSWRImmutable`, `useSWRInfinite`, `useSWRMutation`) and
  TanStack Query's (`useQuery`, `useSuspenseQuery`, the infinite queries, `useMutation`) are one
  reference between two writes of the library store, as each library's source shows. An effect
  that copies them into state (`useEffect(() => setSelected(data?.date), [data])`) is no longer
  "may differ at any render", and its Warning goes; an effect that writes the store, or a key
  computed from the state the effect writes, keeps it, through the store. Not held where the
  value is computed anew at a render: an option the call may pass (`fallbackData`, `fallback`, a
  `use` middleware; `select`, `placeholderData`), options the analysis cannot read (a spread, a
  call, a prop), the whole result object, or any SWR value in a program that imports
  `SWRConfig`. A held member of a summary read through a destructuring is read as held too
  (react-router's `const [searchParams] = useSearchParams()`). Writers added so the store's
  writes stay seen: SWR's `cache` and `useSWRMutation`'s `reset`; a TanStack client's caches and
  default options, its cache writes under their method names off any receiver (a module's client),
  `clear()` off a client no scope binds, and `new QueryClient()` itself. The options are read
  through what the program says of them: a fetcher imported through barrels is a function of the
  program, options a program helper builds are what it returns, TanStack's `queryOptions` and
  `infiniteQueryOptions` return their argument, and a spread of a parameter's default or of a
  literal holds what that literal holds.
- **A call of a function the analysis runs hands it its arguments, and no other
  code** (#485): `1 + make(setN)`, `useMemo(() => merge(inProps), …)`, a
  closure's call, `new K(setN)`, a call of a `useCallback`'s value. Every
  argument of a call the lowering did not splice was handed over before, a
  Warning "called in a useMemo body" in a memo, a hand-over row elsewhere,
  even to a function that neither calls nor keeps it (chakra-ui's
  `mergeProps`: 79 rows). The body's run records what it does with them: a
  call is a write placed in it, a hand-on to code the analysis does not
  follow is a hand-over at that inner call. A spread argument, and any
  argument of a body that calls `eval`, are still handed over at the call.
- An argument a utility takes through a rest parameter, or one past its
  parameters, at a statement-level call (`const l = count(setN, 1)`) is the
  body's `arguments`, not a hand-over (#435).
- A parent's setter a `useMemo` body hands to code the analysis does not
  follow (`useMemo(() => pkgMerge(inProps), …)`) is the hand-over row, an
  Info by default and a Warning under `--warn-unfollowed-hand-overs` for the
  program's code, as the same call in the render body is: it read "called in
  a useMemo body", a Warning, though no call was seen (#468).
- **A function of the program runs where a call hands it a setter, a closure
  or an object reaching one** (#52, #358): an operand, a memo's concise
  return, a closure, a custom hook's body or effect, a builtin's callback
  (`[setN].map(bump)`), not only a statement-level call. Its write is a
  placed row where a hand-over stood, an Error where every step is proven.
  Any other call of it is one the analysis does not follow, as before.
- **A setter handed to program code the analysis does not follow is an Info
  by default** (breaking, #480): `setter-in-render` and `cross-setter-in-render`
  rows saying "handed to a callee with no timing summary" (an element type it
  does not resolve, a call past the inlining budget, a builtin it does not
  model) were Warnings and are now Infos like the ones to a package's code,
  hidden without `--info` and counted in the summary ("N setter(s) reached by
  code the analysis does not follow (M site(s), P of them in package code)").
  `--fail-on warning` no longer fails on them. `--warn-unfollowed-hand-overs`
  (config: `warnUnfollowedHandOvers`) brings them back as Warnings, with today's
  message; the output states when it is on. A row called during render, a
  dispatch row the render itself makes and every `infinite-loop` row keep
  their level (a dispatch in handed code follows the hand-overs, #507). The JSON summary
  gains `hidden_package_hand_overs` and `hidden_package_hand_over_setters`.
  On the corpus 2,489 of 5,924 rows leave the default view (mantine 1,135,
  twenty 847, dub 211, chakra-ui 227; predicted from the last corpus run, the
  nine small repos measured exactly). The oracle reads every program both
  ways: 102 of 1,098 cases go from `tp` to `disclosed` by default (16 from `fp`
  to `tn`), and stay `tp` with the option; fuzz seed 1 × 1,000 has 0
  false negatives and 0 unsound Errors in both readings.
- **A dispatching call in code handed to a callee the analysis does not
  follow is an Info by default** (breaking, #507): a `setter-in-render` or
  `cross-setter-in-render` row saying "this `ref.current.focus()` sits in code
  handed to a callee with no timing summary" states the same ignorance as a
  setter handed there, and takes its level: hidden without `--info` and counted
  with the hand-overs in the summary and the JSON (`hidden_hand_overs`), worded
  "sits in code handed to code of the program the analysis does not follow";
  `--warn-unfollowed-hand-overs` brings it back as a Warning with today's
  message, and one handed to a package's code is an Info in both readings.
  Such a row counts as one site and as the setters its listeners may call, so
  the summary says "N setter(s) reached by code the analysis does not follow"
  where it said "handed to". `--fail-on warning` no longer fails on these rows. A dispatch the render
  itself makes and every `infinite-loop` row keep their level. On the corpus
  103 of the last run's rows leave the default view (mantine 41, twenty 30,
  dub 12, chakra-ui 7, ai-chatbot 4, excalidraw 3, memos 3, next-shadcn 3;
  predicted from that run, the nine small repos measured exactly: 10 rows).
- A context only the program reads and provides (bound by a module to
  React's `createContext`, and used only as `useContext`'s argument, as an
  element's type, `<Ctx.Provider>` or `<Ctx>`, or by a `displayName` write)
  is read as one value: its default joined with every provider's `value`. Its
  `useContext` is no longer an `analysis-limit` Info, its provider is no longer
  an unknown component handing `value` to code the analysis does not see (the
  `setter-in-render` hand-over Warning), and a setter or a closure a consumer
  reads from it and calls while rendering or in an effect is claimed at that
  consumer. A context used any other way (`use(Ctx)`, `<Ctx.Consumer>`, handed
  as a value) keeps the reading before (#28).
- A dependency computed from such a context is no longer "may differ at any
  render without a state change": it moves when a provider of it renders, with
  the slots and the props of the components that build its providers, when
  those render for no other reason (#423).
- `cross-component-infinite-loop` no longer claims a loop through a parent's
  re-render when no dependency of the effect moves with it (the child's own
  state, a literal) and nothing can remount the child: every element on its
  way up is written in its builder's output, and no component on that way
  renders again on the parent's write through a hook (#483).
- **JSON output is schema v3** (breaking): one object per finding with a
  `components` array naming the components it is reported through, where v2
  had one object per component; `summary` counts those rows. The human output
  prints "reported through `<A>`, `<B>`…" on the row. `--fail-on` is unchanged.
- **More Warnings by design**: on the 14-repo corpus, distinct findings go from
  1539 to 2589, Errors stay at 17. Possible loops the analysis cannot rule out
  are now reported, among them effects that depend on a library hook's result
  (#296 and #297 track the precision work).
- Messages name a setter or a slot as the source writes it (`t[1]`,
  `useThing(…).set`, the name the `useState` destructuring declares), never
  with an inlined hook's rename salt.
- A `setter-in-render`, `cross-setter-in-render` or
  `cross-component-infinite-loop` message whose write goes through a value
  that is not the setter names the slot's setter and that value: "setter
  `setSubmitting` is handed to a callee through `payload`", "setter `setN` of
  parent `App` called during render of `Child` through `onX`", where it called
  `payload` and `onX` setters.
- `setter-in-render` reports each setter once, at its strongest site;
  `infinite-loop`'s wording says what a proven loop rests on.
- Analysis is slower on large monorepos now that cross-package imports
  resolve (ADR-045 keeps memory flat; twenty roughly doubles in wall time).
- Faster where names reach large objects (an inlined form library): the
  writer relation and the rules read the member paths of each value a name
  holds once, not once per block; `@mantine/form` 25 s → 15 s, findings
  unchanged.
- Faster closure runs: the solver's tables of a closure body (block order,
  back edges, selecting branches) are built once per fixpoint, not at each
  run; `@mantine/form` 15 s → 14 s, chakra-ui 12 s → 8 s with the change
  above, findings unchanged.
- Faster `infinite-loop` on programs with many effect cycles: a component
  renders only the cycles it carries an edge of; mantine 471 s → 416 s,
  findings unchanged.
- Faster on components rendered from many places: the writer, seed,
  registration and effect-trigger relations are computed once, for the
  analysis of each component that is kept, not for every re-analysis of a
  child or per-site probe; mantine 416 s → 365 s, findings unchanged.
- Faster where many parents hand a child their hooks' closures: a parent's
  closure the child lets escape runs once in the parent, not again in each
  analysis of the child; `@mantine/form` 13.6 s → 9.8 s, mantine 365 s →
  200 s, corpus findings unchanged.
- Faster heap work: heaps cloned from one another share their cells until
  one side writes one, and a join or an order test visits only the cells two
  heaps do not share (ADR-045); mantine 252 s → 184 s, `@mantine/form`
  16.6 s → 14.5 s, findings unchanged.
- Faster where a parent's closure that reads the parent's props escapes in a
  child: it runs once in the parent, no longer in each analysis of the child,
  since a props object belongs to the child it is the input of (ADR-049);
  closures run in a child that does not own them: mantine 527 → 162 (time
  unchanged), twenty 4.8 M → 6 k in the prototype (body runs 46.1 M →
  8.3 M); findings unchanged.
- Faster writer relation and `conditional-hook`: what the walks ask of a body
  alone (its reachability, whether a block runs on every path) and the
  render's dominators the guard witness reads are computed once per
  component, and a value handed again to unseen code over unchanged objects
  reuses the last walk; writer relation mantine 28.2 s → 25.1 s (total
  192 s → 190 s), `@mantine/form` 15.0 s → 14.4 s, chakra-ui unchanged
  (13.5 s), dub's `conditional-hook` 31 s → 4 s in the prototype; findings
  unchanged.
- `always-unstable-deps` also reports a dep that is a new reference at every
  render where it holds an object and a primitive otherwise
  (`items?.filter(f)`, `items && items.map(f)`, `c ? [x] : undefined`), with
  that wording; the loop rules and their Errors still read only a dep that is
  a new reference at every render (#301).
- A state write inside a getter or a setter accessor is worded as what it is
  (`setter-in-render`, `cross-setter-in-render`): "setter `setN` is called in
  the getter of `p`, which runs at every read of `p`. If the render reads it,
  this re-renders on every render", where it said the setter was handed to a
  callee with no timing summary. The level is unchanged (#321).
- The accessor names of #334 leave out two reads no accessor can run: a key
  known to be a number (`rows[i % 2]`), unless an accessor's name spells a
  number or a computed key or a `Proxy` may define any name; and the `length`
  of an array literal or a string, a `Proxy` anywhere or not. Two oracle
  cases go from a false Warning to silent; the local corpus is unchanged
  (memos body runs 44 669 → 44 482, excalidraw and chakra-ui equal), since a
  `Proxy` still makes every other name an accessor's program-wide (#336).
- A read off the props object or a `useRef` object, which React builds as
  plain objects, runs only an accessor a descriptor (`Object.defineProperty`
  and its kin) installed or one of a prototype the program sets: a `Proxy`,
  a literal's or a class's accessor elsewhere no longer makes a prop the
  parent does not pass, or `ref.current`, a possible call. The same read now
  also counts such an installed accessor where it counted none. Two oracle
  cases go from a false Warning to silent; locally excalidraw body runs
  24 923 → 22 856, one Warning added (`props.elements`, a getter of that name
  installed on `window.h`), the other small repos unchanged (#336).
- A member an object literal does not hold reads `undefined` where its
  prototype, `Object.prototype`, cannot hold it: not one of that object's
  own members (`toString`, `valueOf`, …), nor one the program may give an
  existing object (a descriptor of any kind, a member of a literal it makes a
  prototype, a write on `Object.prototype` or on a value that may be it),
  nor any once the program sets a prototype that may be any object. It read
  as anything, so `const { cb } = opts; cb?.(form)` with `cb` absent handed
  `form` to code the analysis does not see, and with #340 every later method
  call off `form` handed it over again; a default (`const { g = h } = {}`)
  is now surely taken. `@mantine/form` 183 → 31 rows and 27 s → 15 s,
  mantine 1137 → 947 rows and 586 s → 232 s (its churn graph 332 s → 10 s),
  the other local corpus repos unchanged; the two entries below move no
  corpus row (#340, #336).
- A branch on a test of a value that is no name — an optional call's link
  (`opts.cb?.(x)`), `opts.cb == null`, `if (opts.cb)` — is decided by that
  value, as a name's test already was: a value that is only `null` or
  `undefined` skips the call, one that is only an object or a function always
  takes it. `opts.cb?.(form)` with `cb` absent hands `form` to nothing, and
  `opts.size?.() ?? fallback` with `size` a function never runs `fallback`
  (#340).
- A call of a value that can only be `null` or `undefined` (`opts.cb(form)`
  with `cb` absent) throws: it runs no body, hands nothing to code the
  analysis does not see and writes nothing, where it read as a call of such
  code; its arguments still run (#340).
- A statement that hands setters to a callee with no timing summary is one
  `setter-in-render` / `cross-setter-in-render` row per component, not one
  per setter and per parent (**breaking** for a consumer that reads one
  setter per row: such a row's `var` and `hook_label` are its first setter's,
  the others are in `setters`): the message counts them and names the first
  three ("61 state setters of parent components are handed to a callee with
  no timing summary (`setOpened` of `StoryBase`, … and 58 more)"), the JSON's
  new `setters` field lists every one (`name`, `parent`, `through`, `var`), and
  every hand-over message now ends with "if it runs it only from event
  handlers, there is nothing to fix". Same findings, same sites: 11 small
  repos and mantine 3,177 → 2,792 rows (mantine 2,002 → 1,712); on the whole
  corpus, measured on CI, 9,446 → 6,832 (twenty 3,826 → 2,290,
  dub 2,443 → 1,750) (#377).
- A setter (or a closure that reaches one) handed to a package's code — a
  component whose name the file imports from a specifier the resolver maps to
  no file, or a member element of an import so (`<AlertDialogPrimitive.Root>`),
  a call of such an import or of a chain of static members rooted at one
  (`runNow(cb)`, `kit.run(cb)`), the arguments of a hook imported so the
  expansion left, in a program none of whose writes has a receiver rooted at a
  package import (`ext.hook = f` replaces what an import reads; `--verbose`
  names the first such write; a write through an alias of the import is not
  seen, the premise the registry stands on too, #400) — is an **Info** of
  `setter-in-render` /
  `cross-setter-in-render`, "handed to package code the analysis does not see",
  shown with `--info` or `"info": true`, where it was a Warning (**breaking**:
  these rows no longer appear by default, and `--fail-on warning` no longer
  fails on them, since no Info sets the exit code). Every other hand-over — a
  builtin the analysis does not model, a receiver handed at a member access,
  an unplaced heap object, a cutoff, a generator, a child it does not resolve,
  a callee that is a parameter, a prop or any other value — stays a Warning:
  that is program code the analysis did not follow. A loop proven through any
  such callee stays `infinite-loop`'s Warning. 11 small repos and mantine:
  rows shown by default 2,792 → 2,615: 177 of the 1,808 hand-over rows become
  Info (memos 105, next-shadcn 18, ai-chatbot 17, shadcn-admin 16, …); in
  chakra-ui a codemod script writes into an import of Node's `events`
  (`EventEmitter.defaultMaxListeners = 0`), so none does there; every other
  row is unchanged. Oracle: 21 cases and 28 of 14,000 fuzz programs React
  loops on are now reported only by this Info (`disclosed`), all through a
  package's callee but one, `handover-alias-member-replaced-loops`, the
  documented alias shape; 4 cases and 12 fuzz programs that settle lose a
  false positive (#394).
- A run that shows no Error nor Warning but met a limit of the analysis — an
  Info row, hidden without `--info` or listed with it — no longer ends with
  "✓ no issues found": it says "no errors or warnings, but the analysis is not
  exhaustive: it met N limit(s), …" and how to list them; a component shown
  by `--show-clean` with hidden Info rows says so instead of its tick, and so
  does the GitHub action's job summary (#394).
- The count of components hidden for showing nothing no longer calls clean a
  component whose only rows are hidden Infos: "N component(s) with no error or
  warning hidden, M of which met a limit of the analysis; rerun with
  --show-clean" (#394).
- The write into a package import that makes every hand-over a Warning (#394)
  now counts only a write that may install code there. A primitive literal
  written with `=`, under any key, does not count
  (`MotionGlobalConfig.skipAnimations = true`,
  `EventEmitter.defaultMaxListeners = 0`), nor does a write through a name a
  parameter or a local binding shadows, nor a reflective writer called without
  what it writes (`location.assign(Pkg.url)`, `map.set(Pkg.key, v)`).
  `Object.assign` and its kin are known by their name on any receiver or
  destructured (`const { assign } = Object`), and a renamed destructuring of
  `Object` / `Reflect` counts, so does a call through a computed member whose
  first argument is rooted at a package import and which has a second
  (`O[k](ext, src)`); `Object` read as a value no longer does. Not seen: a
  writer called under another name (`const a = Object.assign`, `.call`,
  `Reflect.apply`), a computed member call whose first argument is a spread,
  a write through an alias of the import other than a module `const`.
  chakra-ui: 6 hand-over Warnings become Info (379 → 373 shown); the other 10
  small repos and mantine do not move (#403).
- `Array.isArray(x)` is modelled as the builtin it is (ECMA-262 §7.2.2: it
  reads no property and calls no code): a closure or a setter it is handed is
  handed to no code, so it is no longer a hand-over Warning of
  `setter-in-render`. Only the language's global counts: a file that binds
  the name `Array` anywhere, writes into it or assigns it keeps the hand-over.
  The 11 small repos and mantine do not move (#391).
- A module `const` whose initializer is nothing but a static member chain
  rooted at a package import (`export const Dialog = DialogPrimitive.Root`,
  `const run = kit.run`) is that package's element or callee, in its file and
  wherever it is imported, through barrels too: a setter handed to it is an
  Info, as with the chain written in place. A `let` or `var`, a destructuring,
  a call (`styled(X)`, `forwardRef(…)`) or a conditional stays the program's.
  A write through such an alias now counts as a write into the package import,
  in any file (`const e = ext; e.hook = f` was an Info, it is a Warning); the
  premise covers only the other aliases (a `let`, a parameter). memos 214 →
  185 shown (29 hand-overs Info), bulletproof-react 46 → 31 (15), novel 14 →
  13 (1); the other 8 small repos and mantine do not move (#404).
- `cross-component-infinite-loop`'s row of an effect that calls a parent's
  setter, and of an effect whose dispatch's listeners do, says what the
  analysis established: the parent's state is not bounded, the deps not
  proven stable and why each is not (`search` changes with state `search`),
  and that a loop needs a re-render of the parent to change one of them. It
  said "Parent re-renders → child re-renders → effect fires again: infinite
  loop", a re-fire it did not prove and that is false where the deps are the
  child's own state (dub's `Combobox`). Same rows, same level (#421).
- **Breaking** for a reader that took one cycle per row: the churn graph's
  Warning rows of `infinite-loop` and `cross-component-infinite-loop` are one
  row per rule, message family and effect site, within a component and across
  the components it is reported through, standing for every cycle in a new
  JSON `cycles` field: each cycle's component, path and steps (who writes
  which state where, how a change re-runs it, and the step the analysis could
  not prove and why, read off the engine's own reason for the edge). The
  message words the first cycle, says its unproven step ("Not proven: the
  write of `x` at `f.tsx:12` is handed to package code …"), names the next two
  and counts the rest; `--trace` and the GitHub action list them all. An
  effect that calls several parents' setters is one row listing them in
  `setters`. An Error keeps one row per proof, and `--per-component` each
  component's own cycles. The same claims (the set of rule, level, site,
  component and cycle is equal before and after on the 11 small repos and
  mantine, dub and twenty): shown rows 2,779 → 2,755 on the small repos and
  mantine (mantine 1,897 → 1,881, excalidraw 145 → 141, memos 183 → 179),
  dub 1,482 → 1,307 (loop rows 419 → 244), twenty 2,150 → 2,092 (loop rows
  298 → 240), one run each against the base's CI artifact (#421).
- `+` with a string on either side is a string whatever the other operand is,
  and so is a template literal with substitutions: `typeof` of it is
  `"string"`, where it was any value (#419).
- A module `const` initialised by an object literal gives its members: a
  static member chain off it reads what the literal holds there (a primitive,
  a nested object, a string for a template with substitutions), off a
  string or numeric key, in its file and in any file importing it, through
  barrels; a primitive `const` is its value in importing files too. It reads
  unknown, as before, when the program may change it: a write rooted at the
  name or an import of it, an object of the literal read as a value or used
  as a call's receiver, its module's namespace handed on (#419).
- An event name is read as a value: a listener hears, and a
  `dispatchEvent(new XEvent(name))` fires, the strings its name argument
  surely is where the call is evaluated — an imported string constant, a
  member of a module object constant (`EVENT.KEYDOWN`), a hook parameter its
  inlined call site passes such a value (twenty's
  `useListenToBrowserEvent({ eventName: SEND_EVENT_NAME })`). Such a listener
  no longer runs where a program's click, focus move or navigation fires
  some other event. A `let`, a parameter of a body not inlined, an array's
  element or a computed name still hears any event. twenty-website: 257 → 244
  rows, its dispatch rows 31 → 13 (#419, #428).
- A `setter-in-render` / `cross-setter-in-render` row of a dispatching call
  is one row per call, through every component it is reported through
  (`components`), listing every setter its listeners write there (`setters`);
  its message no longer names the reporting component. It was one row per
  component: mantine's `use-combobox.ts` `item.click()` was 79 rows. A
  navigating write is spelled as a write (`location.hash = …`), not a call.
  mantine's `@mantine/core/src`: 306 → 295 rows, its dispatch rows 18 → 7
  (#428).
- A module object a program factory made (`const notifications =
  createStore()`) whose methods read other bindings of their file (a module
  array, a helper) is that object too, read in the files that import it: its
  methods read their file's bindings, renamed where the importing file binds
  the same name, as a body spliced from another file does. `notifications.show()`
  runs `show`'s body instead of reading as a dialog's `show()`: a loop through a
  dispatch in it was silent, and a field's `onFocus` was claimed. A method that
  assigns a binding of its file still leaves the object unread (#422, #428).
- A module object constant whose member is written as the name of a function
  of the program that reads no `this` (mantine's `notifications = { show:
  showNotification, … }`, `modals`) holds that function: a call through it
  runs the function's body, in its file's bindings, instead of reading as a
  dialog's `show()` or an `XMLHttpRequest`'s `open()`, and such a call no
  longer makes the constant unknown (#419, #422, #428).
- A string `enum` is a module binding and an object constant of its
  members: `EVENT.KEYDOWN` of excalidraw's `enum EVENT { KEYDOWN = "keydown",
  … }` reads `"keydown"`, in its file and in a file importing it, so a listener
  registered under it hears that event only; an imported enum was no binding
  at all, and a write into one of its members went unseen (#419).
- A call resolves to a program body, then to a member a package's registry
  entry names off the object its hook returned, and only then to a name of
  the DOM table: next's `router.replace()` / `router.push()` (through a
  program wrapper such as dub's `useRouterStuff` too) is the router's store
  write again, not a `Location`'s navigation, and react-hook-form's
  `form.reset()` no form element's `reset()`. mantine's `AppShellPage` store
  loop, lost to two dispatch rows, is claimed again; the walk and the scan of
  what the program dispatches read the same order (#298, #428).
- The scan of what may change a module object follows scope: a parameter or
  a local named like the constant (`(notifications) => notifications.filter(…)`
  in mantine's notifications store) is that local. mantine's `notifications`
  object was read as changed by its own callbacks' parameter, so
  `notifications.show()` was a dialog's `show()`: those dispatch rows go
  (#419, #422).
- React's `useId()` is a string, as React builds it: its `.replace()` is the
  string method, no longer a `Location`'s navigation firing events during
  the render (`useId(…).replace()` in twenty's charts) (#27, #428).
- An inlined body (a utility, a custom hook, a styled interpolation) that
  binds no `arguments` and no rest parameter is no longer said to hand its
  extra arguments to code the analysis does not see: they are evaluated and
  nothing receives them (#419).
- Faster bodies with loops: the code after a loop runs once the loop has
  settled, not again at each of its iterations with every closure it calls,
  which multiplied across sequential loops and nested calls: mantine 210 s →
  193 s, dub 259 s → 223 s, twenty 2,848 s → 2,706 s, one run each back to
  back on one machine; every row equal, default and `--info`, on the 11 small
  repos, mantine and dub, and on twenty (#466).

### Removed

- The widening arm of `infinite-loop` ("keeps pushing state … to new values"):
  the churn graph claims every loop it claimed (ADR-042 §8, superseding
  ADR-021 §5's fixture). The `handler` witness note kind goes with it.

### Fixed

- A child rendered only after an event was not analysed again when one of its props came to point to
  another object, so what it did with that object was missed: an effect writing at every render
  under `view.mode === 2` gave no row though a click stores `{ mode: 2 }` (#572).
- An instance did not reach its class, so a static member run through it went unrun:
  `this.constructor.m()`, or the `Symbol.species` getter `map`, `filter` and the other array
  methods read. Code the analysis does not see that holds an instance may call them too (#538).
- A module variable kept the value a component's body assigned it across a call of module code the
  analysis does not follow (`y = 1; A.m(); if (y === 2) setN(…)`, with `m` writing `y`): the write
  under the test was read as dead (#568).
- A write or a hand-over under a test the analysis can decide (`if (false)`, `0 ? … : …`, `a === b`
  or `a < b` of known values, `!x`, the `typeof` of a value of one kind) was reported as a possible
  loop write though that side never runs. The side the test rules out now runs nothing, so its
  writes give no row, and a loop whose other guards a decided test removes may now be an Error
  (#544).
- A function passed as a form's `action` or a button's `formAction` was never run, so a state
  write in it was invisible; React calls it on submission, and it is now run like an event
  handler (#496).
- A setter called at the inlining depth cap was reported as a limit (`callback inlining reached
  the depth cap`), though nothing is left out there (#496).
- A component that gives `useDeferredValue` an object it builds renders again after every render,
  even one that changed no state: an effect that stores the same value each time loops there, and
  is now reported (#558).
- A closure raised by a `throw` was lost to the `catch` that receives it, and to any code a
  `throw` out of the function reaches (#562).
- A call to a function of a module written directly as the argument of `useRef`, `useState`,
  `useReducer` or `useCallback` (`useRef(wrap(() => setN(…)))`) lost what it returns, so a loop
  through a closure it hands back was silent (#561).
- A closure read the variables it captures as they were when it was created: an assignment made
  after that (`.then(() => { if (go) setN(…) }); go = true;`) was lost to a callback, the rest of
  an `async` function after an `await`, a generator's body and its code after a `yield`, a
  closure handed to a child, and a closure reading a local its function declares after it, so
  their loops went unreported. A closure now holds its variables: it reads each as it was at its
  creation or as any later assignment, by whatever body, left it, and a test made before an
  `await` or a `yield` no longer holds after it (#531).
- A function called twice (`const a = on(inc); const b = on(nop);`) left the closure, the object,
  the array or the instance of the first call holding what the second one was given, so a loop
  through `a` went unreported. Each call's value now keeps what it was made with; as one
  allocation site stands for both, a finding through either may name what the other holds
  (#553).
- A `useCallback` literal no unseen code holds is no longer run as if it did, and an object handed to a state
  setter is no longer read as held by unseen code: what a call of the callback returns, and the members of
  the state's object, stay known (#553).
- A reducer's dispatch the render schedules on a promise or a microtask went unreported when the
  reducer returns the state it was given. React has no eager bailout for a dispatch: it renders
  the component to run the reducer, and that render schedules the next dispatch (#526).
- `stale-closure` reported a local alias, in the effect, of a value the deps cover
  (`const s = d;` under `[d]`). It reads the alias as the value it names, and names that value
  in its message (#554).
- Calls the language makes implicitly were not run, so what they wrote was lost: the iteration of
  a spread, a `for…of` or an array pattern, `Symbol.hasInstance` under `instanceof`, the getters
  an object spread reads, `Symbol.dispose` under `using`, a `new` of a function, a class's
  `static {}` block and a parent given by an expression (`extends make()`). Each runs where the
  operation stands, with its operand as `this`: a `for…of` steps its iterator before each
  iteration, and a `using` disposes of its value where control leaves the block, by its end, a
  `break`, a `continue`, a `return` or a throw (#530).
- A parameter of an inlined hook that no argument reaches was left unbound, so its default
  (`function useItems({ opts } = {})`) read as an assignment of a free name: a value computed
  from it read as one that may differ at any render. It is `undefined` now, which its default
  then replaces, as in JavaScript, when every read of the hook in the program is a call the
  analysis inlines; a hook read otherwise (an alias, `call`, `apply`, `bind`, a member, an
  argument, a call in a body no inlining runs, a recursion) keeps the parameter unknown, since a
  call the analysis does not see may pass it (#296).
- A tagged template called its tag with the `${…}` values from the first position on, as if
  there were no strings array: the array now comes first, each value at its own position
  (#296).
- A store writer reached otherwise than by its own name wrote nothing: `mutate` handed to a child
  as a prop, a closure `() => router.push(…)` a child's effect or mount runs, a writer a custom
  hook returns under another name, held by a ref, an object or a context value. A store writer
  is now a value, a setter of the store slot: wherever the value goes, a call of it is a write
  of the store where the call runs, as a state setter's is, and one handed to code the analysis
  does not follow is that hand-over, at the setter's level. A loop through it is a Warning (#508).
- A function declaration was bound where its statement stands, not from the start of its scope: a
  call, a deps entry or a handler naming it earlier found nothing, and one written after a `return`
  was never bound at all (`bump(); return <i />; function bump() { setN(n + 1) }`), so their
  loops went unreported. It is now bound before the first statement that can reach it, in a
  function body or a block, the last declaration of a name winning; `var f;` no longer resets a
  function of that name (#529).
- A block-scoped declaration (`let`, `const`, `class`, a function in a block, a `catch`
  parameter, a `for` head, a `switch` case) under the name of another binding overwrote it: after
  `let y = 1; { let y = 5; }` the analysis read `y` as `5`, so a test of the outer value was dead
  and a loop through it went unreported; a setter, a state value, a module constant or a
  component shadowed in a block was lost the same way. Each such binding is now a binding of its
  own scope, closures included; messages still print its source name (#521).
- A `catch` block, a `finally` block and the code after a `try` read a local as it was before
  the `try`, not as the `try` body left it when it threw: after `try { y = 2; throw e; } catch {}`
  a test of `y === 2` was dead and a loop through it went unreported. The handler now reads
  the local as any statement of the body may have left it, and a throw out of the handler
  reaches the `finally` the same way (#522).
- `x++` and `++x` were read as `x + 1`, a concatenation on a string (`"5"++` read as `"51"`,
  not the number 6), and `x++` evaluated to the new value instead of the old: `const z = y++;
  if (z === 0) …` was dead and a loop through it went unreported. An update now converts its
  operand to a number first, and evaluates to the converted old value or the new one (#523).
- A direct `eval` in a component, a hook or a closure of theirs was read as a call handed a
  string: the code it runs could call a setter or assign a local (`eval("y = 2")`) with nothing
  reported. Every binding of the function bodies around it is now handed over at the call, and
  each that is not a `const` may hold any value after it (#501).
- A direct `eval` read none of its module's top-level names or imports: a component it may reach
  was read as mounted only by the elements the analysis places, and a hook it may reach as called
  only where its name is. It now reads every one of them, as any other read of a definition does
  (#501, #296).
- A TypeScript wrapper hid what it wraps from some readers: a hook called through `as`
  (`(useState as any)(0)`, `(React as any).useEffect(…)`, `(useContext as any)(Ctx)`), through
  `<T>x` or as `(useH<T>)()` was no hook call, and a write through one (`(y as any) = 2`,
  `(y as any)++`, `y! += 1`) wrote nothing, so their loops went unreported. Every wrapper with no
  meaning at run time (`as`, `satisfies`, `!`, `<T>x`, type arguments, parentheses) is now
  erased before the analysis reads the program (#520).
- A `break label` out of a labelled block or `if` (a label on no loop) went nowhere: the code
  after the labelled statement was unreachable on that path and a loop through it went
  unreported. It now leaves the labelled statement for the code after it (#524).
- A closure created before a binding it reads, handed to a child inside an object or through a
  context (`const load = () => setN(n + 1); const [n, setN] = useState(0);
  return <Child api={{ load }} />`), reached the child without it, so the child's call of it
  wrote nothing and a loop through it went unreported (#529).
- A state write the render schedules on a microtask — a promise reaction, the
  rest of an `async` body after an `await`, `queueMicrotask` — was read as a
  later turn, like a timer's, and nothing was reported though React loops: the
  microtask runs before the render can be the last one. It is a
  `setter-in-render` (or `cross-setter-in-render`) Warning now, in a `useMemo`
  body and in a function the analysis runs alike, unless it stores what the
  slot holds; a microtask scheduled by code handed to a callee the analysis
  does not follow is that hand-over's (#506).
- A default import of a hook, a utility, a class or a module object resolved to
  a binding the file exports under the importing name, so another body ran in
  place of the default and a loop through the default was missed. Every
  import now asks the module graph for what it names — the file's default for
  a default import, the definition a barrel or a local `export { a as b }`
  forwards — and what the graph does not reach is not resolved (#495).
- A utility that calls `eval` directly (`function run(p) { eval("p()") }`) was
  inlined at a statement-level call and the argument the evaluated code reads
  was lost: React looped with nothing reported. Such a function is no longer a
  utility the analysis follows; what it is handed is handed over at its call
  (#500).
- A TypeScript parameter property (`constructor(private s: S) {}`) was never
  written on the instance, so a method calling `this.s(…)` called nothing; only
  the hand-over of the constructor's argument reported the setter. The
  constructor now writes each one on `this` as it starts, after `super(…)` in
  a derived class (#502).
- A program function an element renders by name is followed whatever its body: one that creates
  no element and calls no hook (`function Beacon({ api }) { api.tick(); return null; }`) was not
  analysed, so a loop through it was only a hand-over row at its parent; the call is now the
  placed row of its body, and the parent's hand-over row goes. Such a function runs only where an
  element names it, never as a root (#492).
- An element's default import renders the file's default export: it was looked up under the
  importing name, so a binding the file also exports under that name ran in its place, and a
  loop through the default was missed. A name asked through `export *` is never a default. An
  element whose name a re-export or a React wrapper (`const D = memo(Dee)`) resolves no longer
  counts as one the analysis cannot place, so the other components of its file can be proven
  mounted: an effect loop there may now be an Error (#494).
- A library's own mutator wrote nothing: an effect on `useSWR`'s `data` that calls its `mutate`
  looped in React through the cache under "no issues found". The registry now names the mutators
  of SWR (`useSWR`, `useSWRImmutable`, `useSWRInfinite`, `useSWRConfig`, `useSWRMutation`, and
  the package's own `mutate` under any import name) and
  TanStack Query (the `QueryClient`'s cache writes, a query's `refetch`, a mutation's `mutate`):
  a call of one outside a handler writes the library
  store, and an effect that re-runs on the library's value and calls it is a possible loop, a
  Warning. A component that calls one of these libraries' reading hooks (`useSWR`, `useQuery`,
  `useMutation`, …) re-renders on a write of the store, so a child it remounts on
  the library's value whose mount-only effect writes the store is a possible loop too (#499).
  jotai, react-redux and zustand are not declared: their writers are still assumed not to write
  ([#512](https://github.com/rboudrouss/reactant-analyzer/issues/512)).
- A closure held in a state slot (`useState({ tick })`, a lazy initializer's
  result, `useReducer`'s initial state, a value a later `setS(…)` or
  `dispatch(…)` stores) called through a read of the slot ran nothing: a
  render, an effect or a child calling it looped in React with nothing
  reported. A slot now points where every value stored into it does, so the
  call runs the closure where it is made (#471).
- What a `useMemo` body with an empty deps list hands to code the analysis
  does not follow (`useMemo(() => make(setN), [])`) gave no row: the memo
  runs once, but that code keeps the setter and may call it at any later
  render. It is the hand-over row of the render's call (#468).
- A context imported through a barrel (`export { Ctx } from "./ctx"`) is the
  context the file declaring it binds: past one re-export level its providers
  and consumers were not known to be one (#30).
- An object or array literal handed to a component the analysis runs
  (`<Seen api={{ tick }} />`, `items={[{ pick }]}`, several JSX children, a
  spread literal) is that component's input, as the same object bound to a
  name is: what it holds was read as handed to unknown code, a
  `setter-in-render` Warning on programs React settles (#472).
- A component's prop that reaches it through a spread (`<Leaf {...props} />`)
  was none of the spread object's members when the component read it
  (`({ api }) => api.tick()`, `props.tick()`): a call of it while rendering
  looped in React with nothing reported. It is the spread object's member
  (#470).
- A top-level binding the program assigns again (`let W = () => …; W = Loud`,
  `let W = memo(Quiet); W = Loud`, a utility or class reassigned before it is
  called or constructed) was read as the function it is initialised with: the
  element or call ran that body while the program runs another, and a loop
  was missed. It is code the analysis does not see; assigning a same-named
  local leaves it as it is (#464).
- The statements after a nested call inside an inlined utility or hook
  (`outer() { inner(); other(set); }`) are still the wrapper's: their calls
  resolved through the component's file, a same-named function of that file
  or none, and a loop was missed or an Error reported on a program React
  settles (#463).
- A handler a listener calls, inside a closure a handed literal holds
  (`columns={[{ render: (u) => <button onClick={() => edit(u)} /> }]}`), is
  that listener's write: it was read as called by the literal's receiver at
  any time, a `setter-in-render` Warning on programs React settles (#453).
- What a closure handed to code the analysis does not see returns (a setter,
  a closure it allocates, an object holding either) is handed there too: a
  receiver calling it while it renders looped in React with nothing
  reported. It is a `setter-in-render` row (#425).
- A child component an element built past the inlining budget instantiates
  (`<><Child onPick={…} /></>` returned by a table column's `render`) was
  neither analysed nor handed its props, and a loop it closes was silent: it
  is analysed there too (#460).
- A setter argument the analysis places at a closure (`setS(c ? f : g)`,
  `setS(fs[0])`, an updater a parent passes as a prop) is called by React,
  which stores its return: it was read as the function itself, a truthy
  reference, and a guarded loop React runs was silent. It is a
  `setter-in-render` Warning (#455).
- A member call named like a builtin (`o.forEach(cb)`, `o.map(cb)`,
  `t.then(cb)`) off an object of the program that holds that member runs
  the program's method, not the builtin: a setter the method calls in the
  render was silent, and a callback the method never calls was read as
  called in the render (#452, #347).
- A guarded functional updater in the render (`if (!s) setS((p) => 0)`,
  `!s && setS(reset)`) settles only when its return kills the guard: the
  proof read the function as the value stored, and a loop React runs was
  silent. It is a `setter-in-render` Warning (#443).
- An effect or memo dep that joins a `useMemo` or `useCallback` value with
  a fresh fallback (`m ?? { v: 0 }`, `m || {}`) is read as the join, not as
  the memo: a loop React runs was silent. It is an `infinite-loop` Error
  when the memo is surely nullish, a Warning when it may be (#444).
- False Error: a memo or callback over a prop the parent allocates and a
  primitive dep (`useMemo(() => ({}), [p0, s1])`) was certified new at every
  render of the child, because the primitive holds no reference. A primitive
  dep is the same value at each render: the effect over it is a Warning
  (#446).
- A member hook call whose receiver no import settles (`api.useX()` over a
  module object, `props.useX()`, a local or a prop shadowing a namespace
  import) runs the program hook of that name or code the analysis does not
  see: its result is the join of the two, and a loop through what the
  receiver holds was silent. The program hook's own loops stay reported, as
  Warnings (#451).
- An array method's callback the analysis does not run as a body of the
  program (`[setN].map(bump)` with `bump` a module function, an import or a
  prop, or a callback past the inlining budget) is handed the receiver's
  entries and the receiver: a loop React runs through it was silent at every
  level, and is now the hand-over Warning (#433).
- A member hook call resolves through its receiver's import: `trpc.useX()`
  or `lib.useX()` with the receiver imported from a package is that
  package's hook, `h.useX()` with `h` a namespace import of a program file
  that file's export. The program's own `useX` used to run in their place,
  and a loop through the package hook's result was verified (#434).
- A dispatching call anywhere in the program, even in a function nothing
  calls, no longer hides the hand-over row of what a literal holds (a
  closure passed as JSX children, an object of callbacks) as a listener's
  write: no dispatch row held it, and a loop React runs got the green tick
  (#439).
- A component element's JSX child is its `children` prop as React passes
  it: one child is the value itself, several an array of them. A function
  child (`<Form>{() => <X onChange={setC} />}</Form>`) the component calls
  while it renders was read as an array, never run, and a loop through it was
  silent; handed to a package's element it is now the Info hand-over, where
  the array read made it a Warning (#440).
- `cross-setter-in-render` no longer certifies an Error for a parent's setter
  called on every render with a value the parent's state may already hold:
  React drops that update and settles. It is a Warning, worded as a possible
  re-render; a write of a new reference at every call stays an Error (#447).
- A DOM method that fires an event before it returns — `form.reset()`,
  `form.submit()`, `checkValidity()` / `reportValidity()`, the popover and
  dialog methods, an `AbortController`'s `abort()`, an `XMLHttpRequest`'s
  `open()` / `send()` / `abort()`, `print()`, `stop()`, `history.pushState()`,
  a `Location`'s methods and navigating setters, the Navigation API's
  `navigate()`, `execCommand()` — runs the listeners of its own events where
  it is called, as a `click()` does: an effect that resets a form whose
  `onReset` writes state, or aborts a controller whose signal's `abort`
  listener does, was silent though React loops (#428). A method of a
  string, a number, a boolean or `Object` / `JSON` / `Math` / `Reflect`
  (`"…".replace()`, `Object.assign()`) is none of them.
- A dispatch reaches a listener only along its event's path: an event fired
  at the window, its `navigation`, an `AbortSignal`, an `XMLHttpRequest` or a
  `CloseWatcher` never reaches a host element's `on*` prop, nor one fired at
  the window a `document` listener. `history.pushState()`, a `Location`
  write, `controller.abort()` or `print()` no longer run a component's
  `onClick` / `onAbort` / spread handlers, and a `window.dispatchEvent` no
  longer runs a `document` listener in the walk (#428).
- A global a closure's body reads free (`Object`, `window`) is the global
  there too, as around the closure: `Object.assign()` in a function a hook
  returns (`@mantine/form`'s `getInputProps`) no longer dispatches events to
  every listener of the program, and a closure's `window.dispatchEvent()`
  fires at the window only. On the mantine form package: 91 → 56 rows, the
  72 `Object.assign()` rows gone, the same rows as before #428 (#428).
- A listener hears its events per kind of target: a host element's `on*`
  prop or spread hears what fires at an element and, at the document, only
  `onSelect`'s `selectionchange`. A `window.open()` or an unknown `open()`,
  which may be `document.open()`'s `readystatechange` at the document, no
  longer runs every spread's or package component's handler (ai-chatbot
  `shell.tsx:106`, memos `AttachmentIcon.tsx:37`). A function handed to a
  package as a listener hears any event at any kind (#428).
- A DOM method of a name dispatches only on a receiver that may have that
  interface: `window.open()` and `navigator.clipboard.write()` dispatch
  nothing, `window.print()` and `window.stop()` only the window's events,
  `location.replace()` / `history.pushState()` / `document.write()` their
  own interface's; a receiver the analysis does not know (a prop, a
  parameter, a package's value) still runs every interface's method of
  that name (#428).
- A handler a spread brings to a host element (`<button {...props}>`) is a
  listener a dispatch reaches, as a written `onClick` is: the `on*` members
  of the spread object when the analysis places it, else everything the
  spread value holds. An effect that clicks such a button whose handler
  writes state was silent though React loops (#430).
- False Errors: a sync callback whose receiver may be empty
  (`(xs ?? []).forEach(() => setV(…))`), an unreadable deps argument on a
  mount-only effect, a memo over a fresh dependency, `frozen-initial-state`
  at a call site that cannot carry the feeder.
- `missing-deps`: a spread in a deps list is judged by its elements, a
  `useEffectEvent` value is never a missing dep, a row always has a position.
- `server-component-hook` no longer lists `useId` and `useDebugValue`.
- Next's `useSelectedLayoutSegments` is no longer read as held (it returns a
  new array at each call), and the Pages Router's (`next/router`,
  `next/compat/router`) `push`, `replace`, `reload`, `back`, `prefetch` and
  `beforePopState` are navigators with no stable identity: effects that
  depend on them are reported (#299).
- An effect that depends on a router hook's held value (`useLocation`, Next's
  `useSearchParams`, …) and navigates — through `navigate`, `router.push`, the
  `useSearchParams` setter, a `<Navigate/>`, in any phase but a handler — is
  reported as a possible loop (Warning); so is one that depends on a memo over
  such a value, and a loop through two components. The URL is one store slot
  the analysis does not own (ADR-046, #298).
- A reducer or a functional updater that rebinds its state parameter before
  returning it (`if (a === "x") { s = s + 1; } return s;`) is no longer read
  as returning the state unchanged: the loop it drives is reported (#214).
- `state-mutation` is an Error only when one run mutates the state object and
  then hands that same object to its setter; a mutation and a set on exclusive
  branches, in different handlers, in a loop or a callback are a Warning that
  says the write-back is possible (#180).
- An optional chain skips its rest when a `?.` link is nullish: a write in an
  optional call's arguments, after `a?.b`, or in an index (`cb?.(setN(n + 1))`,
  `ref.current?.x(setN(…))`) is a possible write, a Warning where it was a
  false Error (#301). The skip test is part of reading the chain: a
  `[a?.b]` dep still covers `a?.b?.()` and `a?.b.c(x)` in `missing-deps` and
  `stale-closure`.
- `setter-in-render` anchors a setter reported at several equal sites at the
  first one in the source, whatever order the analysis walks them in (#301).
- `??`, `??=`, an optional link and a written `x == null` / `x != null` hold
  neither `null` nor `undefined` where the test fails: `a?.map(f) ?? []` and
  `(c ? [1] : undefined) ?? []` are a new array at every render again, an
  `infinite-loop` Error and `always-unstable-deps`'s "a new reference every
  render"; a write that leaves `undefined` settles an `x != null` guard. A
  strict `=== null` / `=== undefined` still drops only the value it names
  (#303).
- A dependency that is a new reference on one path and something else on the
  other — `imported ?? {}`, `config.opts || []`, `prop ?? {}`,
  `c ? CONST : {}`, or a memo it recomputes — may be new at every render with
  nothing it is computed from moving: `infinite-loop` reports the effect as a
  possible loop (Warning) where it was silent (#304).
- An element read keeps the elements it may select: an index or a key no
  constant names (`arr[c ? 1 : 0]`, `cfg[k]`), a read directly off a literal
  (`[x ?? {}][0]`, `{ a: {} }.a`), an element past a spread or an elision, or
  copied by a spread. A dependency on an element that may be a new object is
  a possible loop (Warning), and one that surely is a loop as it would be
  through a name; it was silent (#307).
- `JSON.parse(text)` is any JSON value and `structuredClone(x)` a primitive
  `x` itself: each is a new reference only where it holds an object. A
  dependency on one is a possible loop (Warning) and `always-unstable-deps`
  says "where it holds an object"; `JSON.parse("1") ?? {}` and a reviver's
  result were a false Error, `structuredClone(1)` a false Warning (#306).
- An array method's result (`map`, `filter`, `flat`, `flatMap`, `slice`,
  `concat`, `toSorted`, `toReversed`, `toSpliced`, `with`; `split`) is a new
  reference at every render only off a receiver known to be an array (a
  string for `split`): a literal, a builtin's new array (`Object.keys(o)`,
  `xs.map(f)`), a name or a memo every value of which is one. Off any other
  receiver — a prop, a state value, a hook's result, an object of the
  program's own class whose `map` returns `this` — it may be new:
  `infinite-loop` is a Warning, "may differ at any render", and
  `always-unstable-deps` does not fire. `None.map(f)` (ts-results,
  Immutable, a local class) was a false Error (#312).
- A write in a closure the effect runs (an IIFE, a local or render helper, a
  `useCallback` body, an array callback, a timer) stores what its own names
  hold: a local, a parameter or a lowering temp that shares its name with one
  of the effect or the render is not read as that one, and a helper called by
  name sees the names where it is written, not where it is called. The loops
  it drives were silent (#310).
- An effect re-runs at every render for certain, and a write changes its
  slot for certain, only where the component's own run allocates the value:
  a prop the parent allocates — through a destructuring default too
  (`{ p = 0 }`) — is new only when the parent renders. Such a loop is a
  Warning where it was a false Error; a default the child allocates
  (`{ p = [] }` given `undefined`) stays an Error (#309).
- A message names the value of `a ?? b`, `c ? x : y`, `a && b` or `a?.f()`
  by its source text (an effect that depends on `obj?.get()`, a prop
  `a ? onX : onX`, a registrar `(a ?? window).setInterval`), never by a
  lowering temp (`__t0`); the human `var:` tag is left out for such a value
  (#293).
- `stale-closure` and `derived-state` read a slot and its setter through a
  stored pair (`const t = useState(0)` then `t[0]`, `t[1]`; `const t = [v,
  setV]`; the destructured result of a hook returning one), as the loop rules
  do; a stale capture through a pair is a Warning. A slot reached through such
  a pair is named as the component calls it (`t[0]`, `n`), never `state #2`
  (#288).
- A slot written only through a stored pair (`t[1](x)`) is no longer read as
  a slot that never changes: `frozen-initial-state` reports a child seeded
  from it as it does for a destructured parent; it was silent, or an Info
  for the child's own pair (#288).
- A `for…of` variable is an element of the iterated value, as an array
  method's callback parameter is: a setter it holds writes its slot and an
  object it holds is the state it sits in. `for (const set of [setN])
  set(n + 1)` in an effect or the render, a child iterating its parent's
  setters, and `for (const item of items) item.count++` before
  `setItems(items)` were silent.
- A call of a generator or an async function is a new object (an iterator, a
  promise), not the value its body returns, and an `await` is unknown: what a
  `yield` or a `return` hands out reaches the code that consumes it, so a
  setter a generator yields writes its slot (`for (const f of gen(setN))
  f(n + 1)` was silent) and an effect depending on `load()` re-runs at every
  render. A generator's body runs only when driven: a write in it is a
  Warning where it was a false Error (#317).
- A setter called in the render through a callback's parameter is a render
  write: an array method's callback receives the receiver's entries, an IIFE
  or a helper its arguments. `[setN].forEach((set) => set(n + 1))` was
  silent; it is an Error, as the IIFE and helper spellings now are (they were
  a Warning), and a Warning where the entry may not be called (a named
  receiver, several entries). A child calling the setters its parent hands it
  this way is reported as its `for…of` twin is, and a parameter named like a
  render setter is no longer read as that setter (#316).
- `state-mutation` reads a callback's parameter as what the call passes it:
  `items.forEach((item) => item.count++)` (or a `map` callback, a nested
  one, an IIFE given `items`) before `setItems(items)` is a Warning, as the
  `for…of` and indexed spellings are; it was silent. A prop's entries
  mutated this way are a prop mutation (#318).
- A parameter holds everything it may: its argument, every argument from a
  spread on (`run(...args)`), its default (`(f = setN) => f(n + 1)` called
  with nothing or `undefined`), every value its body assigns it, the member a
  destructuring pattern reads (`([set]) => …`, `({ s }) => …`), and an array
  method's receiver (`(set, i, arr) => arr[i](…)`); a receiver the analysis
  cannot list (`xs.flatMap(f).forEach(…)`) may call any setter that flows
  into it. Each was silent in the render or an effect, and a parameter the
  body reassigns read as its argument only (#316). A call keeps its spread
  arguments: those after a spread no longer bind to a shifted parameter.
- A function a hook hands back is a closure wherever it goes: a parent's
  `useCallback` (a literal, or `useCallback(f, deps)`) or `useEffectEvent`
  value that writes its state, called by a child's effect through a prop,
  is the possible loop the arrow it memoizes already was; it was silent
  (#320). A call through such a value held in an object or a prop now runs
  its body, as an arrow's: slower on code built that way (mantine, locally:
  282 s → 764 s).
- A name whose value reads the name itself (`acc = [...acc, f]`,
  `o = { a: o.a }`, `hs = [...hs]` handed to a callee) may hold anything
  past its first unfolding: the analysis no longer aborts on a stack overflow
  on such code (chakra-ui), and a setter the name may hold is still a write.
- An awaited value may be a new object at any render: an effect depending on
  one, as a prop of the async component that awaits it, is a possible loop
  (Warning) again; it was silent since #317. It is never a certain new
  reference, so `always-unstable-deps` does not claim it.
- A handler's parameter holds whatever the event or the child calling it
  passes, never the render's binding of the same name: `const v = 0; …
  onClick={(v) => setS(v)}` no longer stores `0` into `s` (#314).
- A parent's closure that a child lets escape (to an element's handler, an
  unknown callee, a generator) writes the parent's state, never a child's
  setter of the same name: the child's state no longer moves with it (a
  false `missing-deps`, a missed `redundant-set-state`).
- A parent's closure that a child calls (a prop, an object member) sees its
  own scope: its setter is the parent's even where the child declares one of
  the same name, so a loop it arms in the parent is reported and the child's
  state no longer moves with it (#326).
- A name rebound to another value is no longer the setter it was first bound
  to: `let s = setA; s = onX; s(5)` writes the parent's state through `onX`
  (the loop it arms was silent) and no longer `a` (a false
  `unnecessary-rerender`); a rebinding on one branch, or in another effect,
  may write either (#327).
- A call whose callee may be a closure of the component or something the
  analysis does not see (`const f = make ?? mk`, a prop, a setter) holds what
  the closure returns: `const g = f(); g()` runs the closure `mk` returns, and
  the loop it arms was silent (#328).
- A call of a value that may be any of more than eight setters
  (`const f = fs[i]; f(n + 1)` over nine setters) writes every one of them;
  it wrote none, and the loop it arms was silent (#329).
- A custom hook's body inlined into a component no longer takes the
  allocation and call sites of what the component hands the hook (an
  argument, an initializer, a deps list): two closures, or two calls, were
  read as one.
- A closure in an object or array handed to a callee that runs callbacks
  (`Array.from(hs)`, an array method) and cannot run the object itself is
  handed to that callee: it may run, and its writes count — `Array.from(hs)
  .forEach((h) => h())` was silent in the store.
- The writer rows every loop rule reads come from what the fixpoint ran at
  each call (ADR-047), not from names the walk re-binds: a closure that
  flows through an array method's result (`hs.map((h) => h).forEach((h) =>
  h())`), a returned closure called (`const h = mk(); h()`), a computed
  member (`tbl[k]()`) or a setter held in a container handed to unknown
  code now writes; a same-named variable of another body is no longer read
  as a setter (#287); one slot is one row per call site, printed with what
  the source wrote there or the slot's own setter, never a lowering temp;
  a write through a helper called with different setters is a Warning
  (#292, #316, #322).
- A rest parameter is the array of the call's arguments from its position
  on, and a function's `arguments` the array of all of them; from a spread
  on, an argument may sit at any position and the length is unknown. A
  setter passed to `(...fs) => fs[0](x)` or read through `arguments[0]` is a
  write placed where the call runs, as through a positional parameter, not
  only a setter handed to a callee; a rest parameter named like a binding of
  the enclosing scope no longer reads that binding (#324).
- `setter-in-render` and every rule's own scan of a body read what the
  fixpoint ran at each call (ADR-047), never a setter by name: an
  unconditional render write through a helper, a returned closure, a member
  of a literal or a callback a literal receiver surely runs (`[1].forEach(cb)`,
  `[1].forEach(setN)`) is an Error, as the direct call is; a render write
  through a filtered, sliced or mapped array of closures, a `for…in` over an
  object of closures or a render-phase `reduce` is reported where it was
  silent (#330); a closure that only carries a setter into an event handler
  is no render write; one slot spelled two ways at one site is one finding;
  a write in a concise `useMemo` body has a location (#314).
- An array or object literal handed to a callee that runs callbacks
  (`Array.from([setN], f)`) is handed on: a setter it holds may be written.
- A guarded write settles only on a value the next pass computes again: in
  the render, one that reads no slot a render write moves, no name a
  function assigns, no memo of a moving slot and no call that may return
  another value (`const x = n + 1; if (n !== x) setN(x)`, `Math.random()`,
  two writes chasing each other's slot); in an effect, no impure call and no
  name a closure assigns. Each was a silent loop; a guard on a value an
  unseen function returns (`getSafeScale(value)`, a prop's `get`) is now a
  Warning (#331).
- A closure reached through a builtin the analysis does not model is handed
  to it with the call's receiver: `h.bind(null)`, `h.call(null)`,
  `h.apply(…)`, `[h].slice()`, `[h].filter(f)`, `[h].concat(…)`,
  `[h].values()`, `[h].reduce(…)` may run it. `[h].at(0)`, `find`,
  `findLast`, `pop`, `shift` and `get` return one of the receiver's entries, `sort`,
  `reverse`, `fill` and `copyWithin` the receiver with its positions lost.
  Each call of such a closure, in the render or an effect, was silent (#330).
- A call of a local function is what its bodies returned wherever it sits,
  not only under a `let`: `const o = { f: mk() }; o.f()`, `[mk()][0]()`,
  `mk().go()`, `someCall(mk())`, `<Child onX={mk()} />` run or hand over the
  closure `mk` returns, and so does a callee written as a literal
  (`[h][0]()`). Each was silent, in the render and in effects (#333).
- React's `useEffectEvent` is a known hook again (no `analysis-limit` Info):
  its result is a new function at every render whose call runs the argument.
  Called in an effect with no deps, it is an `infinite-loop` Error again, as
  before the writer walk read the call relation (#320); called during a
  render, where React throws, it is never one. A library's `useEvent` or
  `useEffectEvent` stays unknown.
- A member read through a getter is a call of its body, and a write through a
  setter accessor a call of the setter: `const o = { get p() { return {}; } }`
  then `[o.p]` (or `const d = o.p`, `const { p } = o`) is a new reference at
  every render, an `infinite-loop` Error where it was silent, and a getter or
  setter that writes state is reported where its member is read or written
  (#321).
- A member read off an object the analysis does not place (a module-level
  literal, one handed down as a prop, a class instance kept in a memo, a
  class's static member) whose name some getter or setter of the program
  defines (an object literal's, a class's, a descriptor of
  `Object.defineProperty` and its kin; any name under a computed one or a
  `Proxy` trap) is a call the analysis cannot see: a dependency read that way
  may change at any render, a possible `infinite-loop` Warning where it was
  silent, and the receiver escapes there (#334).
- A `new` of a class the program defines (in the file or imported) runs its
  constructor with its arguments and builds an instance whose methods,
  accessors and field arrows are the class's bodies, `this` the instance; a
  parent class the program defines constructs it too. A setter the
  constructor keeps and a method of a memoised instance calls in the render
  (`useMemo(() => new K(setN), [])` then `k.run()`) is a `setter-in-render`
  Warning where it was silent, and a constructor that may return another
  object (a singleton) no longer makes the `new` a new reference at every
  render: a possible loop where it was a false `infinite-loop` Error (#335,
  #311).
- A module-level binding a body writes (a `let` the render assigns, a member
  of a module `const` object) is a slot every render of every component may
  read: a setter or a closure stored there is called wherever module code the
  analysis does not run calls (a module object's method, a utility called
  where it is not inlined), or the binding is called or handed on by name, in
  that call's phase and component. `setter = setN` then `o.run()` in the
  render is a `setter-in-render` Warning where it was silent, the same in two
  effects with no deps an `infinite-loop` Warning, and in a child's render a
  `cross-setter-in-render` Warning (#335).
- `this` in a non-arrow function is what the call binds it to: the receiver
  of a method call (`o.run()`), the object an accessor reads or writes,
  unknown for any other call; an arrow reads its enclosing function's.
  `{ set: setN, run() { this.set(…) } }.run()` in the render is a
  `setter-in-render` Warning where it was silent, and so is a getter of the
  same literal that calls `this.set` (#338).
- A member read that runs a getter (or a write that runs a setter accessor)
  is a call of it where the read is, in the read's region and phase, wherever
  the accessor was defined: a getter of a literal or a class instance a
  mount-only memo builds, or of a module object, that writes state is a
  `setter-in-render` Warning where the render reads it, an `infinite-loop`
  Warning where an effect with no deps does, where both were silent; its
  message says the render reads (or writes) the member (#337).
- False Errors: a component mounted only through an element the analysis
  cannot place (`<Comp/>` with `Comp = c ? A : B`, `<parts.C/>`, a mapped list
  of components, a default import under another name, itself) was read as a
  root that stays mounted, so its every-render loop was certain where the
  element may unmount it. It is a Warning now (#313).
- False Errors: a counter loop whose slot an event handler also writes without
  stepping it the same way (a reset button) was certain, on the reading that
  no event fires without a user. Code the analysis does not see may click
  (`el[m]()`, a bound `click`, a library) in the step's own batch and restore
  the value: such a loop is a Warning now (#313).
- `frozen-initial-state` is an Error only when every write of the slot runs on
  an event and stores nothing the render holds: an effect gated by an opaque
  deps list, by a value computed from the prop or by another prop, or a write
  through a callee the analysis does not see, re-syncs the slot where no sync
  was recognised. Each was a false Error; it is a Warning now (#313).
- `frozen-initial-state` is an Error only when a call site in the component
  that owns the feeding state renders the consumer with no guard and no `key`,
  outside closures: a `key={user.name}` or a guard (`{open && <Child/>}`) may
  remount it, or hide it whenever the prop moves, and the consumer then reads
  the new value. A Warning there now, as when no call site is visible (#313).
- A hook bound to what a call of one of the file's functions returns
  (`const useX = make(a)`, exported and imported elsewhere included) is the
  closure that function returns, run as the hook's body, with the call's
  arguments for its parameters: its state and its effects are analysed, and a
  loop in them, silent behind an `analysis-limit` Info, is reported. So is a
  program wrapper around a hook (`const useX = wrap(useY)`) (#342).
- The function a hook value calls may be another file's, imported directly or
  through a re-export (`import { make } from "./make"; const useX = make()`):
  its closure is the hook's body, its own hooks named as its file names them,
  an argument a `const` primitive of the binding's file (any other name is
  any value there). A loop in it, silent behind an `analysis-limit` Info, is
  reported (#344).
- A value written into an object the analysis does not place — the global
  object (`globalThis.set = setN`, `window.x = f`, a name bound to it), a
  parameter's member, what a call it does not run returns — is handed to code
  it does not see, a bare setter included: `setter-in-render` (or the loop
  rule, in an effect) reports it at the write, a Warning, where the render
  calling it back through that object was silent (#339).
- A setter stored in a ref (`r.current = setN`, `useRef(setN)`) and called
  back through `r.current(…)` — in the render, or in an effect whose deps it
  moves — is reported, a `setter-in-render` or `infinite-loop` Warning, as a
  setter stored in an object literal is; it was silent (#351).
- A body inlined from another file — a custom hook, a hook value's closure, a
  utility, a class's construction — reads a module `const` as its own file
  binds it, not as the component's file binds the same name: a loop its own
  constant drives is reported where it was missed (#354), and a hook whose
  own constant settles it is no longer a possible loop (#36). A name its file
  imports or keeps in a module `let` is never the component's `const` either.
- The hooks a custom hook of another file brings into a component — its
  `useReducer`, effects, memos and callbacks, a hook value's closure's, a hook
  it calls in turn — name the reducer and the classes their own file defines
  or imports, not those the component's file binds under the same name: a
  loop the hook's own reducer or class drives is reported where it was
  missed, and one the component's homonym drove is no longer reported (#356).
- A name a custom hook's `useReducer`, `useState`, `useRef`, deps or nested
  hook call reads is never a local of the calling component, as a name its
  body reads already was: a loop the hook's own reducer, or the value it
  hands the hook it calls, drives is reported where a homonym of the
  component hid it, and a module `const` of the hook's file it hands on is
  that `const`, not any value: no `missing-deps` for it (#356).
- A method an object, an array or a function of the program does not hold
  as its own is a builtin of its prototype, whatever its name: unless the
  analysis models it, the receiver is handed to it. A closure reached through
  `[h].valueOf()`, `h.valueOf()` or `{ f: h }.valueOf()` and called, in the
  render or an effect, was silent; it is a Warning, and so is a setter a
  class holds as a static member, reached through a static method called off
  the class (`K.run()`). `hasOwnProperty`, `propertyIsEnumerable` and
  `isPrototypeOf` return a boolean and hand nothing over (#330).
- A value written into a member of a function (`f.go = setN`, `f.go = h`)
  is handed to code the analysis does not see at the write, as one written
  into an object it does not place: the analysis keeps no member of a
  function, and the call back through it (`f.go(…)`), in the render or an
  effect, was silent (#330).
- A value that may be an object or `null`/`undefined` keeps the closures the
  object holds: `{ ...(c ? { onDrag: () => setN(…) } : null) }` handed to
  code the analysis does not see (a prop called in the render) hands them
  over, where it was silent, and a method one instance of a class lacks in
  an earlier pass no longer reads as code the analysis does not see (#340).
- A method call whose callee the analysis does not run — a module function
  read as a member, a package's function, a prop, a library object's method —
  hands that code its receiver, its `this`, as well as its arguments, and so
  does a method past the inlining budget that reads `this`.
  `{ set: setN, run }.run()` with `run` a module function or a package's, in
  the render, was silent; it is a `setter-in-render` Warning. A setter an
  object holds is now handed over wherever a method the analysis does not see
  is called off that object (#340).
- A `for … of` or `for … in` whose head is a member or a pattern
  (`for (o.f of xs)`, `for ([a, b] of pairs)`) writes it at each iteration,
  and so does a write to a member under a type assertion (`(o.f as T) = …`,
  `(o.f as T)++`) or an increment of a private field: the member, or the
  names, kept their earlier value, and a closure stored there and called in
  the render was silent (#340).
- What the program may put on `Object.prototype` follows `Object` and
  `Reflect` only where they are spelled as such: any other read of either (an
  alias `const O = Object`, a destructuring `const { defineProperty } =
  Object`, `Object[k]`, an argument, an export) or of one of their reflective
  functions (`Object.defineProperty.bind(…)`) means any member may be there,
  as a getter or as data. A getter installed through such an alias and read
  off a literal, a props object or a ref, in the render, was silent (#366).
- A spread of a value that may be an object literal or any other object
  keeps what the literal holds: `{ ...(c ? { f: () => setN(…) } : x) }`
  handed to code the analysis does not see hands `f` over, where it was
  silent (#363).
- An accessor the analysis does not see, run at a read or a write of an
  object it places, is handed that object at the read, and a setter the
  value written: every setter and closure they reach may run there. A getter
  installed on `Object.prototype` that calls a member of its receiver
  (`(o as any).label` running `this.run()`), in the render, was silent; it is
  a `setter-in-render` Warning (#334).
- A conversion the language makes implicitly calls the `valueOf`,
  `toString` or `Symbol.toPrimitive` of the object converted, own or
  inherited from a literal named as its `__proto__`, with that object as
  `this`: a template literal, `+`, the other arithmetic, bitwise and
  relational operators, `==` against anything but `null`, unary `+`/`-`/`~`,
  a computed key (`o[k]`, `k in o`), and the entries of an array `join` or a
  conversion joins. `` `${o}` ``, `o + 1`, `+o`, `o < 2`, `o == 1`,
  `[o].join()` and `` `${[o]}` `` with a `toString` or `valueOf` that writes
  state, in the render, were silent; they are a `setter-in-render` Warning.
  An object whose prototype the analysis does not place (a class instance,
  a spread of an unplaced value) is handed to the conversion it may run, and
  so is a literal to a `toString` getter installed on `Object.prototype`
  (#360).
- A computed key of an object literal or a class converts its expression
  where it is evaluated: `{ [k]: v }` and `class { [k]() {} }` with a `k`
  whose `toString` writes state, in the render, were silent; they are a
  `setter-in-render` Warning (#370).
- React converts an element's props to strings: the JSX runtime an
  element's `key`, React DOM every prop of a host element it writes to the
  DOM but the `on*` handlers, the `ref` and the children (a `<textarea>`'s
  child is its value), and each member of a `style` object. `<div
  title={o}>`, `<div style={{ width: o }}>` and `<Item key={o} />` with an
  `o` whose `toString` writes state were silent; they are a
  `setter-in-render` Warning (#371).
- An accessor the analysis does not see, run at a read or a conversion, may
  be module code, which may call what any module binding holds: a getter a
  module installs on `Object.prototype` that calls a closure the render
  stores in a module binding, read or converted off a literal in the render,
  was silent unless the literal itself was read off a module binding; it is
  a `setter-in-render` Warning (#372).
- A getter or a setter past the inlining budget runs later, as a method
  there does: it is handed its receiver when it reads `this`, and a setter
  the value written. `o.run = () => setN(n + 1)` three calls deep, with a
  setter `run` that calls what it is given, was silent; it is a
  `setter-in-render` Warning (#373).
- A name one side of a branch binds and the other does not (hooks after an
  early return, on one side of a custom hook's condition) keeps the setter it
  holds where the sides meet, whichever side binds it: the effect's write was
  lost when the binding side came second, and its loop was silent (found with
  #344).
- A hook value whose function may return one of several closures (`if
  (debug) return () => 0; return () => { useState… }`, or `debug ? a : b`),
  in the same file or another, runs the one the program picks at module
  time: every closure is analysed, a loop in one, silent behind an
  `analysis-limit` Info, is reported, and its hooks are not
  `conditional-hook`s, since every render of a run calls the same closure
  (a condition inside the closure still is one) (#344).
- A function bound through parentheses or a type assertion (`const create =
  ((s) => …) as Create`, `const useX = (() => …) as () => number`) is the
  function, hook or component it wraps: it was none of them, its calls were
  opaque and a loop in it was silent (found with #383).
- A hook that calls another file's hook of its own name (a `useStore`
  wrapping an imported `useStore as useBase`, zustand's `useStore =
  create(…)` running its `react.ts`'s `useStore`) runs it: the recursion guard
  took the homonym for the hook itself, so it stayed a hook the analysis does
  not see and a loop in it was silent (found with #383).
- A hook value whose function hands back another program call's value
  (zustand's own `create`: `s ? createImpl(s) : createImpl`), up to three
  calls deep, or a program function by name, in the same file or another,
  runs what that call returns or that function: a loop in it, silent behind
  an `analysis-limit` Info, is reported (#383).
- A JSX element whose name is imported from a package (or any specifier the
  resolver maps to no file) is that package's component, which the analysis
  does not see, never a same-named component of the program: twenty's 83
  `<Trans>` from `@lingui/react/macro` ran twenty-sdk's `Trans` instead.
  One rule for every reader of the component tree: an import is followed
  through a barrel's re-exports, and only a name the file neither declares
  nor imports falls back to the one component or custom hook of that name,
  none when several files define it. A child imported through a barrel is
  no longer analysed a second time as a root, which overwrote its parent's
  result and silenced its loop (#389).
- A JSX element whose name a scope binds — a parameter, a destructured prop,
  a local, a function declared in the body (hoisted), a `catch` or loop
  binding, a module destructuring — is that binding's value, never the file's
  import of the same name nor a same-named component of the program:
  `const Quiet = Loud; <Quiet/>` ran the imported `./Quiet` and was silent
  where React loops, and a parameter shadowing a package import was an Info
  "handed to package code". A `const` that chooses among names and strings is
  each of them (`asChild ? Slot : "button"`: the package's `Slot` or a host
  button, an Info; `const Q = Quiet` renders `Quiet`), and a write through
  such a `const` counts as one into the package import. Any other value is
  evaluated at the element: a string is a host element; anything else is a
  child the analysis does not see, handed the props and its own type, which
  React calls in the render (a component a hook returns, capturing a setter),
  with an `analysis-limit` Info saying so. An element a custom hook builds is
  a child of every component that calls the hook, never also an entry point
  analysed with unknown props, whose pass replaced its parent's result: the
  loops through dub's `const { XModal } = useXModal(); <XModal />` are kept,
  and what a hook's body builds (a `useCallback`, a `useMemo`) is read as
  remounting at any of its runs, as a closure's elements are: a remount loop
  through a hook-returned component is claimed (#411).
  Oracle: 20 new cases, 7 `fn` of the base now `tp`, 4 `fp` now `tn`. Shown rows: ai-chatbot 54 → 50,
  bulletproof-react 31 → 28, novel 13 → 9, shadcn-admin 35 → 34 (hand-overs
  to radix's `Slot` now Info), mantine 1,712 → 1,711 (a story's `ContextModal`
  no longer runs for `modals[ctx]`), the other 7 small repos unchanged;
  on CI dub 1,437 → 1,461 (no loop finding lost, 30 gained) and twenty
  2,171 → 2,095 (#392).
- A call that dispatches events (`ref.current.click()`, `focus()`,
  `dispatchEvent`) runs, where it is made and in that body's phase, every
  listener of the program its event may reach: a host element's `on*` prop
  whatever it holds (a setter, a prop, a call result), in any component (an
  ancestor's the event bubbles to), an `addEventListener` argument, a package
  hook's argument timed as a listener (`useOnClickOutside`). Before, it ran
  only the dispatching component's own handler literals, so a render or an
  effect that clicked a button whose `onClick` is a setter, a parent's
  setter handed down or a parent's handler was silent although React loops.
  A listener hears what React DOM registers its prop for (`onChange` hears
  `click`); a `click()` or `requestSubmit()` fires any event, `focus()` and
  `blur()` the focus events and `change`. Oracle: 9 new cases, 4 `fn` of the
  base now `tp`, 1 `tn` now a tolerated `fp`. Shown rows, with the
  narrowings below: twenty 2,094 → 2,146, dub 1,394 → 1,406, mantine 1,711 →
  1,845, excalidraw 111 → 135, ai-chatbot 50 → 54, chakra-ui 373 → 379, memos
  185 → 183, the other 6 small repos unchanged; mantine's run takes 312 s
  instead of 175 s (#407).
- The writes a dispatching call's listeners make are one row of that call, at
  the call: "this `ref.current.click()` fires events during render, and the
  listeners they may reach call …", with the call in the JSON's `dispatch`
  and every setter in `setters`; an effect's call is one
  `cross-component-infinite-loop` row. Each write is still judged on its own
  first (#407).
- A call the analysis resolves to program bodies alone is no dispatch,
  whatever its name: a program object's `emit` or `focus` runs those bodies,
  and fires events only through a dispatch in them (#407).
- `onChange` hears what React DOM 19.3.1 runs it for, `change`, `input` and a
  checkbox's `click`, not the `focusin` / `focusout` / key events of its
  polyfill path, which no engine React 19 supports takes; nor does it hear the
  `change` a control fires on losing the focus, which React DOM filters out by
  its value tracker. So a `focus()` no longer reaches every `onChange` of the
  program (#407).
- In a program that dispatches events, a JSX prop of an element a `useMemo`
  builds, and a package hook's argument its DOM listener runs
  (`useOnClickOutside`), are read as the event handlers they are, as the
  render's own props are, since every dispatch claims what they write: no
  hand-over Warning says they go to a callee with no timing summary (#402).
- An event name written through a module-level `const` string of the same
  file (`addEventListener(PING, h)`, `dispatchEvent(new Event(PONG))`) is
  that string, so the listener hears that event only (#407).
- A `focus()` or `blur()` on a ref the component binds only to its own host
  elements fires its focus events at that element: an `onFocus` on a leaf
  element elsewhere (an input of another component) is no longer reached; the
  blur of a `focus()` still reaches every `onBlur` (#407).
- A JSX name is a host tag only when the JSX transform reads it as one: a
  lowercase ASCII first letter, a `-` or a namespace. `<_Loud/>` and
  `<$Quiet/>` render their binding, and a function so named is a component
  when its body is one's; they were host elements, whose props were DOM data
  and listeners, and the component never ran. Oracle: 4 new cases, 2 `fn` of
  the base now `tp`. Shown rows: mantine 1,845 → 1,846 (`_Box` is analysed:
  its `useSxTransform?.()` is a conditional hook call), the 11 other small
  repos unchanged (#410).
- A host element's `ref` runs at commit, as React DOM calls it, not on an
  event: it is a layout effect of the component, with the `ref` and what holds
  the element mounted (the conditions above it, its `key`s) as deps, so a
  `ref` that is a new function at every render, or a setter on an element its
  own write unmounts, is a loop claim where it was an event handler's write
  and silent. A `ref` a spread brings (React 19's `ref` prop) is called too,
  and a `focus()` in a `ref` fires its events at commit. Oracle: 15 new cases,
  8 `fn` of the base now `tp`, 2 `tn` now tolerated `fp` (a fresh
  `(node) => setEl(node)`, a parent's setter forwarded as a child's `ref`).
  Shown rows: excalidraw 135 → 145, mantine 1,846 → 1,897 (most a `ref` on
  an element a component element receives, read as mounting at any render),
  the 10 other small repos unchanged (#412).
- A call through a value that may be several closures or setters (a prop two
  elements fill with two closures) stores what any of them stores: its writer
  row kept the first closure's value alone, a single `0` where the other
  closure steps the parent's state, so the churn graph had no edge and only
  the cross-component arm claimed the loop React runs. With that arm switched
  off, 3 fuzz seeds ×300 go from 1 `fn` to 0, and 14 seeds ×1000 have none.
  Oracle: 3 new cases (two loops the graph now claims alone, their settling
  neighbour `tn`); the 11 small repos and mantine unchanged, and no new claim
  on dub or twenty (#421).
- A registered listener (an `addEventListener` callback, a host element's
  `on*` prop, a package hook's listener) runs where it is registered only
  when some dispatch of the program may fire an event it hears: a program
  whose dispatches are `focus()` calls no longer runs its `keydown`,
  `resize` or `storage` listeners at registration, which run on a user's or
  the browser's event only. A `click()`, a `requestSubmit()`, a dispatched
  value and a listener whose event name is not known still mean any event.
  Shown rows: chakra-ui 379 → 377, shadcn-admin 34 → 32, the 9 other small
  repos, mantine, dub and twenty unchanged (each of these fires some `click()`
  or `requestSubmit()`, #427) (#422).
- A module `const` a program function of the same file made, every return of
  which is an object literal (`const channel = createChannel()`), is that
  literal: `channel.emit(x)` runs the literal's `emit`, so it is no dispatch
  of any event, and a `dispatchEvent` in its body is seen where `emit` is
  called. Where the program may have changed the object (a member written, the
  object handed on, a call of anything but one of its methods, a return that
  is no literal, a method reading `this`), the method stays one of a module
  object the analysis does not run, as before. Shown rows: dub 1,307 → 1,306
  (`storageEventChannel.emit()` is no dispatch: 203 setter claims leave, one
  Warning appears at the effect that calls it), twenty and the 12 other repos
  unchanged (#422).
- A `click()`, a dispatched `click` and a `requestSubmit()` fire what the HTML
  Standard lets them fire before they return, not any event: the `click` and
  the activation behaviour of any element (a checkbox's `input` and `change`,
  a form submission's `invalid`, `submit` and `formdata`, a `reset`, a
  `command`, a popover's or dialog's `beforetoggle` and `cancel`, a
  navigation's `navigate`, `popstate` and navigation API events, focus
  moves). A program's `keydown`, `resize`, `scroll` or `storage` listener no
  longer runs where it is registered because the program clicks a button or
  submits a form. Shown rows: dub 1,306 → 1,297 (loop pairs 848 → 798),
  ai-chatbot 54 → 49, next-shadcn 41 → 39, memos 179 → 178; twenty, mantine
  and the 8 other small repos unchanged (twenty and mantine still dispatch
  events whose names the analysis does not know) (#427).
- A function handed as a prop to a child component the analysis does not see
  (a package's component, an element value it does not resolve, a name several
  files define, a component rendering itself, a context provider's `value`)
  runs at an unknown time, a render included, as an unknown callee's argument
  does: a setter it calls or holds is a `setter-in-render` Warning and a loop
  through it is claimed, where it was read as an event handler and silent
  (React's `<Profiler onRender>`, a child that calls its prop from an effect).
  Host elements' `on*` props and a seen child's props keep their event
  timing. Cost on 11 small repositories and mantine: 1,353 → 3,005 rows, all
  Warnings, most on closures that package components call on events only
  (#325).
- A component written inside React's `memo(…)` or `forwardRef(…)` (nested
  ones too, `memo(forwardRef(…))`) is analysed: it was no component, so
  every rule was silent on its body, and a parent rendering it saw an unseen
  child whose props ran at an unknown time. `forwardRef`'s second parameter
  is the element's `ref` and its props are without it (`props.ref` is
  `undefined`, as in React: a test of it is read on the arm React takes);
  `const X = memo(Y)` and `export default forwardRef(Y)` stand for `Y`,
  defined in the file (a `forwardRef` of an imported `Y` stays unseen). Only
  React's own `memo` / `forwardRef` count; other higher-order components
  (`styled`, a library's `factory`) stay unseen. On 11 small repositories
  and mantine: 483 more components analysed, 3,005 → 3,177 rows, all
  Warnings (−239: a prop the now-seen child calls from an event; +411: the
  new components' own findings, and closures they forward to a package's
  component) (#64, #394).
- What a statement hands to code the analysis does not see at a member read,
  a member write or a conversion (#334, #339, #360), and the accessors it
  runs, are the hand-over of the copy of the statement that ran it, not of
  every statement at its position: two components that inline one hook no
  longer share what its statements hand over, so a child is no longer told
  it holds the setter of a parent that never renders it, and a statement
  lowering gave no position no longer shares one row with the whole program.
  twenty: 18,809 → 3,826 rows (`cross-setter-in-render` 17,358 → 2,386,
  all Warnings), unchanged under its `foreignRealmFiles` assumption; 11
  small repositories and mantine unchanged (#390).

Earlier unreleased work, already on main: the concrete oracle (#191), one
slot-write transfer and "warn unless convergence is proven" (#192), an Error
loop proven on the whole batch (#194), the size/S issues (#195), one CFG
solver (#196), the merge condition (#220).

[Unreleased]: https://github.com/rboudrouss/reactant-analyzer/compare/v0.7.0...HEAD
