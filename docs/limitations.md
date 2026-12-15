# Known limitations

What reactant does not see, what it may report wrongly, and where the perimeter
ends. Every entry links to its issue, which carries the repro, the cause and the
shape of the fix. This page is the summary; the tracker is the detail.

**Open work lives on the [issue tracker](https://github.com/rboudrouss/reactant-analyzer/issues).**
Useful filters: [`soundness-bug`](https://github.com/rboudrouss/reactant-analyzer/labels/soundness-bug)
(the analysis is wrong, not merely imprecise),
[`precision-fn`](https://github.com/rboudrouss/reactant-analyzer/labels/precision-fn) (missed
findings), [`precision-fp`](https://github.com/rboudrouss/reactant-analyzer/labels/precision-fp)
(spurious findings). Limits closed as deliberate decisions are filed as closed
[`wontfix`](https://github.com/rboudrouss/reactant-analyzer/labels/wontfix) issues, so the reasoning
stays citable.

## Two registers, and they must not be confused

A **defect** means the analysis returns an under-approximation or reports
something false. Those get fixed.

A **trade-off** means the analysis stays sound and is only imprecise. Those get
decided.

Everything under *Confirmed defects* is the first kind. Everything else on this
page is the second.

**Checked against React.** The termination claims (`infinite-loop`,
`setter-in-render` and their cross-component forms) are tested against real
React by the oracle under `oracle/` ([semantics.md](semantics.md),
[ADR-043](adr/ADR-043-react-is-the-concrete-oracle.md)): a program that loops in
React must get a finding on a component the loop re-renders — or, where the
setter was handed to code the analysis does not see or does not follow, the Info row that says so (the oracle's
`disclosed`, see `setter-in-render` below) — and an Error must
come with a program that does not settle. The programs the
analyzer gets wrong today are listed, one per file, in `oracle/cases/` with
their issue.

## Confirmed defects

These drop or falsify information the analysis then relies on.

None known.

**How to tell in general.** A run that read everything it was pointed at, and
met no limit (no Info row, shown or hidden), ends with `✓ … no issues found.`;
one that met a limit says it was not exhaustive instead. A run that did not
read everything never prints that line, and lists
what it skipped under `not analyzed:` (`blind_spots` in the JSON schema). That
covers the whole cross-file family: unloadable aliases, dropped files, and
imports resolving outside the analysed set. A reference the analyzer could not
pin to one component is reported too, as an `analysis-limit` on the component
that writes it (see *Cross-file limits*).

## What reactant may miss (false negatives)

- Hooks and callees it cannot reach. A function handed to code the analysis does not see — an
  npm-package callee (`pkgFn(() => setN(1))`, `new IntersectionObserver(cb)`), a hook it does not
  inline (`useTable({ onClick })`), React through an element's `on*` or `ref` (whose writes are
  also read at commit, below), an object the heap
  does not place (`props.box.current = cb`), what such a function returns, a callback past the inlining
  depth, and every `useCallback` body — runs with the
  handlers, at an unknown time [#254](https://github.com/rboudrouss/reactant-analyzer/issues/254):
  its writes reach the state store as possible writes, never as writes of the body that handed it
  over. So a loop it closes in an effect is claimed only through the slot values it moves, as a
  Warning [#19](https://github.com/rboudrouss/reactant-analyzer/issues/19). A builtin method the
  analysis does not model receives the call's receiver too
  [#330](https://github.com/rboudrouss/reactant-analyzer/issues/330): `h.bind(null)`,
  `h.call(null)`, `[h].slice()`, `[h].filter(f)`, `[h].values()` hand `h` over, so it runs at an
  unknown time even when the result is never called (a Warning React may not confirm), and a
  write through `bind`, `call` or `apply` is never an Error. Only `at`, `find`, `findLast`, `pop`,
  `shift`, `get` (an entry of the receiver) and `sort`, `reverse`, `fill`, `copyWithin` (the
  receiver, its positions lost) are read for what they return, and `hasOwnProperty`,
  `propertyIsEnumerable`, `isPrototypeOf` as a boolean. A builtin is known by its method name,
  or by its receiver: a method an object, an array or a function the analysis places does not
  hold as its own is its prototype's, so a name the table does not know hands the receiver over
  as well (`[h].valueOf()`, `h.valueOf()`). The analysis keeps no member of a function: a value
  written there is handed over at the write, and a method called off one the program wrote it
  into (`f.cancel = …; f.cancel()`) hands the function over too, so it may run (a Warning React
  may not confirm). A method of code the analysis does not see
  (`props.onPick(x)`, a library object's) is handed the object it is called on as well as its
  arguments (#340, below). A conversion the language makes implicitly is a call of the `valueOf`,
  `toString` and `Symbol.toPrimitive` (a member under a computed key) of each object the operand
  may be, own or inherited from a literal its `__proto__` names, with the object as `this`, at the
  conversion [#360](https://github.com/rboudrouss/reactant-analyzer/issues/360). The converting
  positions are the operands of `+` (a template literal), of the other arithmetic, bitwise and
  shift operators and of `<`, `<=`, `>`, `>=`; both of `==` and `!=` unless one is a `null` or
  `undefined` literal; the key of `k in o`, of `o[k]` and of `o[k] = v`; a computed key of an
  object literal or a class (`{ [k]: v }`, `class { [k]() {} }`), where it is evaluated
  [#370](https://github.com/rboudrouss/reactant-analyzer/issues/370); the operand of
  unary `-`, `+`, `~`; and every entry of an array `join` or a conversion joins (`[o].join()`,
  `` `${[o]}` ``). `===`, `!==`, `typeof`, `!`, `&&`, `||`, `??`, `instanceof`, a condition and a
  `switch` convert nothing. A callee the analysis does not run (`String(o)`, `JSON.stringify(o)`,
  `"a".concat(o)`, `[o].toString()`) is handed its arguments and its receiver, so a `toJSON` or
  `toString` they reach runs there. A literal or a plain object that holds none of those members
  converts through `Object.prototype`'s, a function through `Function.prototype`'s: nothing of the
  program runs. An object whose prototype the analysis does not place — a class instance or a
  class, an object a spread of something unplaced filled, a library's object — may inherit one it
  does not see, which is handed the object, as a method call's receiver is (a Warning React may
  not confirm: `` `${{ ...props.a, onClick }}` `` reports what `onClick` writes). A value the
  analysis does not place came from code that holds it already. The other calls the language
  makes where an operation stands run the same way
  [#530](https://github.com/rboudrouss/reactant-analyzer/issues/530): the iteration of a spread
  element or argument, a `for…of` and an array pattern (`Symbol.iterator`, the `next`, `return`
  and `throw` of what it returns, the `done` and `value` of what a step returns), the
  `Symbol.hasInstance` of the right operand of `instanceof`, the `Symbol.dispose` of a `using`
  declaration's value, and the own getters an object spread reads. `Symbol.species`, which an
  array method reads off its receiver's class, is not run: an instance does not reach its class
  [#538](https://github.com/rboudrouss/reactant-analyzer/issues/538). React converts an element's props
  too [#371](https://github.com/rboudrouss/reactant-analyzer/issues/371): the JSX runtime an
  element's `key` (a component's included, and a key a spread brings), React DOM every prop of a
  host element it writes to the DOM — all but the `on*` handlers, the `ref` and the children,
  except a `<textarea>`'s — and each member of a prop's object (a `style`'s values, `__html`), and
  for a spread every member it brings. React DOM converts them where it mounts the element and at
  a commit that changes the prop; the analysis converts them where the element is built, at every
  render, in the render phase: a prop React converts only at the mount, or only when it changes,
  or tests only for truthiness (`hidden`, `disabled`) is a Warning React may not confirm. The writer relation reads one
  the render hands to such a callee or hook — a literal, or a name bound to one or to a
  `useCallback` value, or one held by an object or array it hands over — as a possible render write
  [#262](https://github.com/rboudrouss/reactant-analyzer/issues/262),
  [#264](https://github.com/rboudrouss/reactant-analyzer/issues/264). React's
  `useEffectEvent` is the exception: its argument — a literal, or a name bound to one or to a
  `useCallback` value — runs where a name bound once to the function it hands back is called, as a
  `useCallback` value does, and a call through its value runs the argument: surely outside a
  render, when the argument is one closure; during a render React throws instead, and such a call
  is still read as possibly running it, never as a certain write. A function a hook hands back is where every
  reader finds a closure, wherever the value goes (a prop a child calls, #320): a `useCallback`
  literal's closure, `useCallback(f, deps)`'s `f`, what a memo returns, `useEffectEvent`'s
  argument. A package's wrapper with no summary (`useCallbackRef`, a library's `useEvent` or
  `useEffectEvent`) is a hook the analysis does not inline: its argument runs with the handlers,
  and a write through it is never an Error. A few package hooks have a timing of their
  own (`engine::timing`): `use-debounce`'s `useDebouncedCallback(fn, wait)` runs `fn` deferred
  when it gets no options and its result is only called, cancelled or listed in deps (a `flush`, a
  `leading` option or a result handed elsewhere keep it of unknown timing), and `usehooks-ts`'s
  `useOnClickOutside` runs its handler as a listener. Options literals are timed by member: the
  response callbacks (`onSuccess`, `onError`, `onSettled`) of `next-safe-action`'s `useAction`,
  `swr`'s `useSWR` and `@tanstack/react-query`'s `useMutation` are deferred, and
  `react-dropzone`'s drag and drop callbacks are listeners. `@tanstack/react-table`'s `on…Change`
  run in any call of a table API, during a render included, and keep the unknown timing, as does
  any other member and an options object handed by name. A callback handed to a member of such a
  hook's result is timed the same way when the member is certainly that result's (`form.register`,
  or `register` destructured once off it): `react-hook-form`'s `register(name, { onChange, onBlur
  })` runs them as listeners, and `useMutation().mutate(vars, { onSuccess, … })` and
  `useSWRMutation().trigger(arg, { … })` defer their response callbacks. A
  closure reached through a
  local function's parameter (`const f = (g) => g(); f(() => setN(1))`) or an array method's
  callback parameter (`fs.forEach((f) => f())`, the parameter being the array's entries) runs
  where it is called [#253](https://github.com/rboudrouss/reactant-analyzer/issues/253): through
  the parameter it is the one closure the call hands the function, and nothing else is handed it
  [#485](https://github.com/rboudrouss/reactant-analyzer/issues/485); through the entries it is a
  possible write, the call not being proven to be of that one closure. A callback the analysis
  does not run as a body of the program — a prop no parent's literal places, a function of the
  program it does not resolve (a default export, #55), a closure past the inlining budget — is
  handed what the method passes it, the receiver's entries and the
  receiver: a possible write at the call, a Warning, where a callback it runs may give the Error
  [#433](https://github.com/rboudrouss/reactant-analyzer/issues/433). A member call named like a
  builtin (`r.map(f)`, `r.then(f)`) runs the member where the heap places `r` at an object of the
  program holding it, and the builtin wherever else `r` may be
  [#452](https://github.com/rboudrouss/reactant-analyzer/issues/452). Off a receiver the heap does
  not place — a prop, a hook's or a package's value — the builtin is a premise: a package's
  method of that name (`query.then(f)`, an immutable `List.map(f)`) is read as calling `f` within
  the call, in its phase, with ⊤ arguments, which place nothing (handing them over would reach
  nothing more: a value of the program reaches a package only where it was handed over, which
  runs its closures there); a package that calls `f` later, at a render, is outside what that
  reading covers, and so is a method of the program reached through such a receiver that keeps `f`
  to call it later
  [#457](https://github.com/rboudrouss/reactant-analyzer/issues/457). The writer rows every loop rule reads
  are the fixpoint's own answer (the call relation, ADR-047): a call writes the setters and runs
  the bodies its evaluations saw, joined over every context, and a value handed to code the
  analysis does not run writes, at that point, every setter it reaches and runs every closure it
  reaches, of unknown timing. A row is keyed by (call site, slot, region): one slot spelled two
  ways at one site is one row, printed with what the source wrote there, else the slot's own
  setter. A call through a value that may be several closures or setters (a prop two elements
  fill differently) is one row too, which stores what any of them may store: a single value
  known in advance only when each stores that same one
  ([#421](https://github.com/rboudrouss/reactant-analyzer/issues/421)). **A helper called with one setter in one place and another elsewhere writes either at
  every call of it**, so a write through it is a Warning, never an Error; an Error through a
  helper's parameter needs every call of the helper to pass the one setter. Past the walk's depth
  the writes of a body still count, unplaced. `setter-in-render`, the cross-component arm of
  `infinite-loop` and every rule's own body scan (`stale-closure`, the mount guards, a pack's
  `body_setter_calls`, `calls` and `reads`) read the same relation: no rule matches a setter by
  name. `setter-in-render` and the cross-component arm read a JSX prop's or a registered
  listener's write as the event handler it is even in a program that dispatches events itself,
  where the loop rules read it as ⊤ ([#219](https://github.com/rboudrouss/reactant-analyzer/issues/219)):
  a render or an effect that dispatches an event to such a listener holds the listener's writes
  as its own, at the dispatching call, which is where they report it
  ([#407](https://github.com/rboudrouss/reactant-analyzer/issues/407)). What a literal handed to
  code the analysis does not follow holds (an object or an array handed on, the closures in them)
  is ⊤ on its own and never a listener's write, so no dispatch drops its row
  ([#439](https://github.com/rboudrouss/reactant-analyzer/issues/439)); a literal handed to a
  component the analysis runs is that component's prop, as a name bound to it is
  ([#472](https://github.com/rboudrouss/reactant-analyzer/issues/472)). Only React DOM's
  handlers are listeners by default: a host element's `on*` prop, and a component's prop where
  the analysis runs the component, whose own bodies say when it calls it. A component element's
  JSX children are its `children` prop as the JSX runtime passes them, read as any named prop:
  one child is the value itself (a function child is the function the component may call),
  several are an array of them, the text React keeps included
  ([#440](https://github.com/rboudrouss/reactant-analyzer/issues/440)). A child component the
  analysis does not see — a package's, an element value it does not resolve, a name several files
  define, a component rendering itself — may call what it is handed at any time, a render
  included: each prop is handed to unseen code, as an unknown callee's argument is, so a setter
  it holds or a closure writing one is reported (`setter-in-render`'s hand-over row: an Info for
  any such child, a Warning for one that is not a package's under
  `--warn-unfollowed-hand-overs`, see below)
  [#325](https://github.com/rboudrouss/reactant-analyzer/issues/325). The cost is an
  Info row on every closure handed to a package's component that calls it on events only (a
  library `<Button onClick>`); no package component carries a timing summary yet, and a
  per-prop declaration of the ones that run their props from listeners is the route to remove
  them ([#394](https://github.com/rboudrouss/reactant-analyzer/issues/394), through
  [#297](https://github.com/rboudrouss/reactant-analyzer/issues/297)'s declarations). A rest parameter (`(...fs)`) and `arguments` are the arrays of the call's arguments
  [#324](https://github.com/rboudrouss/reactant-analyzer/issues/324); from a spread on an argument
  may sit at any position, and `fs.length` / `arguments.length` are not modelled, so a guard on
  them never rules a write out. A function of the program a component's bodies name runs, to the
  inlining depth, where a call hands it what code may call — a setter, a closure, an object
  reaching one — at any position: a statement, an operand, a closure, a memo's concise return,
  and wherever a builtin calls it back [#52](https://github.com/rboudrouss/reactant-analyzer/issues/52).
  Any other call of it is one the analysis does not follow, its value unknown; a name the
  component binds, or that two files whose code it runs resolve to two functions, is not resolved
  (fail closed). A call whose every body the analysis runs hands its arguments to those
  bodies and to no other code: a call of a parameter, a store, a return are recorded there, and a
  hand-on to code it does not follow is a hand-over at that inner call
  [#485](https://github.com/rboudrouss/reactant-analyzer/issues/485); an argument a rest parameter
  takes, or one past the parameters, is the body's `arguments`, at a spliced call too
  [#435](https://github.com/rboudrouss/reactant-analyzer/issues/435). A spread argument runs its
  source's iterator at the call (#530, above) and still hands the source over there, and so does any
  argument of a body that calls `eval` directly, which reads its parameters by a name the analysis
  does not see [#500](https://github.com/rboudrouss/reactant-analyzer/issues/500). A setter
  or a closure called through a call that returns it (`get()(x)`, `makeSetter()(x)`,
  `api.get()(x)`) is written where the call's value is read: off the converged envs of the render,
  an effect or a handler [#46](https://github.com/rboudrouss/reactant-analyzer/issues/46), and off a
  run of the body by the fixpoint itself, at the call
  [#246](https://github.com/rboudrouss/reactant-analyzer/issues/246),
  [#314](https://github.com/rboudrouss/reactant-analyzer/issues/314). That value is the call's in
  every position, not only under a `let` — a member, an element, an argument, a prop, a callee
  ([#333](https://github.com/rboudrouss/reactant-analyzer/issues/333)) — joined over the call's
  runs in the pass, and unknown where no body ran (a callee the analysis does not see, past the
  inlining budget). A setter or `dispatch` *call* in any expression
  position, `wrap(setN(1))`, a `&&` or ternary arm, a branch condition, a JSX prop, writes its slot
  [#169](https://github.com/rboudrouss/reactant-analyzer/issues/169); it is the callee's *inlining* that is not.
- **What code given a value may run.** It may call any closure it reads off the value, through
  members at any depth, with any arguments, at any time, and gets back what each returns, which it
  may call in turn [#425](https://github.com/rboudrouss/reactant-analyzer/issues/425). A closure one
  of those only creates or captures runs where it flows: called by its body, handed on, returned,
  or put on an element [#453](https://github.com/rboudrouss/reactant-analyzer/issues/453). An
  element is read as mounted, never opened: no code given it reads `element.props`. So a host
  element's `on*` handler is that element's listener, and a component element's props are its own
  analysis's, which runs past the inlining budget too
  [#460](https://github.com/rboudrouss/reactant-analyzer/issues/460). Missed: code that reads a
  child element's props and calls a handler there while it renders or in an effect — a component
  the analysis runs (`props.children.props.onClick()`), one it does not resolve (a member element,
  a `cloneElement` wrapper with no JSX of its own), a package's, a callee it does not follow
  [#465](https://github.com/rboudrouss/reactant-analyzer/issues/465). A state slot points where
  the values its own component stores into it do — its initial value, a lazy initializer's result,
  a setter's argument, an updater's or a reducer's return
  ([#471](https://github.com/rboudrouss/reactant-analyzer/issues/471)) — but a value another
  component stores through the setter it was handed is not placed: a read of the slot calls only
  what the owner stored, and a closure the other component stored there from an effect is missed
  [#486](https://github.com/rboudrouss/reactant-analyzer/issues/486).
- **What a custom hook returns reaches the caller.** A setter, a slot value or a closure a hook
  returns in a literal (`return [v, setV]`, `return { v, setV, inc }`) is the caller's own alias
  of it once the hook is spliced (#185). Any other shape reaches the caller through the values
  ([#216](https://github.com/rboudrouss/reactant-analyzer/issues/216),
  [#233](https://github.com/rboudrouss/reactant-analyzer/issues/233)): a container kept under a
  name (`t[1](0)`, `api.setV(0)`), a nested destructuring (`const [{ setV }] = useSlot()`), a
  memo, which is the literal its body returns (`return useMemo(() => [v, setV], [v])`), or may
  be when another return is something else (`if (c) return null`,
  [#240](https://github.com/rboudrouss/reactant-analyzer/issues/240)), and a
  ternary of literals (`return c ? [setV, v] : [v, setV]`), whose member may be a setter or
  something else and writes the setter when called, as a possible write. A name bound to several
  setters writes each of them, as a possible write of each
  [#202](https://github.com/rboudrouss/reactant-analyzer/issues/202). A name bound to a literal on
  one path and to something the heap does not place on another reads the literal's members as
  possibly something else too: a possible write, never a certain one. A closure called through a
  member path (`api.inc()`) is walked where the converged values point it, in render as in an
  effect; its write is a certain one only when the path certainly names one literal closure that
  nothing may rewrite (`api` used only to read its members). One only passed, to a callee or a JSX
  prop (`setTimeout(api.inc)`, `onClick={api.inc}`), is walked with the timing a literal there
  gets, never as a write at the call [#239](https://github.com/rboudrouss/reactant-analyzer/issues/239).
  A setter read off a value is surely
  written only where every block exit binds it to that setter. A hook call nested
  in an expression (`return [v, useCallback(…)]`, `c && useMemo(…)`) is extracted like one
  written as a statement. A setter joined with a value the analysis cannot see into (`c ?
  wrap(setV) : setV`, `wrap` unknown) is still a possible write of it
  [#238](https://github.com/rboudrouss/reactant-analyzer/issues/238); a call of a value nothing
  names a setter in writes nothing (#19). Still missed: an array entry past a spread, and a setter
  stored under a computed key no literal spells (a closure stored there is walked).
- A context only the program reads and provides is one value: its default joined with every
  provider's `value`, flow-insensitively, whichever provider is nearest
  [#28](https://github.com/rboudrouss/reactant-analyzer/issues/28). That is a context a module binds to
  React's `createContext`, used in the run's files only as `useContext`'s argument (one hook call
  per use), as an element's type (`<Ctx.Provider>`, `<Ctx>`) or by a `displayName` write, every
  provider element of which a component's bodies write, its own or a custom hook's: its value is
  then the one an analysis of that component under any input sees. The run's files are the
  program, as for module bindings: a provider or a consumer in a file outside the run is not seen,
  and an argument every call of the run omits is `undefined` (#296), even for a hook a library
  exports to programs outside the run ([#535](https://github.com/rboudrouss/reactant-analyzer/issues/535)).
  A consumer reads a reference a provider allocates as moving with what it is computed from, and
  an object of the value as one other consumers may write into. Any other context keeps the
  reading ⊤ at `useContext`, and its provider hands `value` over as an unknown component does: a
  context read with `use(Ctx)` or `<Ctx.Consumer>`, handed as a value (to a function, a class's
  `contextType`, chosen at run time), made inside a component, imported from a package, a
  provider with a spread or written outside a component's bodies (a utility, module code), a
  `useContext` call no hook call stands for (in a nested function).
- React's own hooks are run as models written from React's source
  ([ADR-050](adr/ADR-050-react-hooks-are-models-inlined-as-custom-hooks.md)). What they do not
  state: whether a `getSnapshot` hands back one value until its store changes, and what the program
  writes into that store, so a `useSyncExternalStore` call is an `analysis-limit` Info and a loop
  through its snapshot is reported only where `getSnapshot` may return an object it builds; the
  pending submission `useFormStatus` reads, which may differ at any render; `use`, read as an
  ordinary call. A `ref` the analysis cannot resolve (a prop) given to `useImperativeHandle` may be
  a callback that calls the handle at commit, so its methods are followed there. A dispatcher of
  React's (`startTransition`, an action's `dispatch`, `addOptimistic`) handed to code the analysis
  does not follow is not reported as a hand-over. `useId` is a string of unknown content
  [#27](https://github.com/rboudrouss/reactant-analyzer/issues/27).
- Cross-component rules need the parent to be reached top-down. A parent analyzed only intra leaves
  `cross-component-infinite-loop` silent [#20](https://github.com/rboudrouss/reactant-analyzer/issues/20).
- `server-component-hook` under-reports when any import on the path to a server module is unresolved
  [#29](https://github.com/rboudrouss/reactant-analyzer/issues/29), or reaches a workspace package
  through a compiled entry, whose directives are the build's and not in its source [#48](https://github.com/rboudrouss/reactant-analyzer/issues/48).
- Per-rule residuals: `state-mutation` on an escaped alias [#23](https://github.com/rboudrouss/reactant-analyzer/issues/23), `stale-closure` when the
  callback does not resolve syntactically [#24](https://github.com/rboudrouss/reactant-analyzer/issues/24), `frozen-initial-state` on primitive props
  and memo-chained seeds [#25](https://github.com/rboudrouss/reactant-analyzer/issues/25), provider detection inside an inline arrow
  [#30](https://github.com/rboudrouss/reactant-analyzer/issues/30), and `redundant-set-state` on a reference: the domain
  knows a reference is stable, not which one it is, so `setV(A)` while `v` holds `A` is not
  reported, the price of not reporting `setV(B)` [#179](https://github.com/rboudrouss/reactant-analyzer/issues/179).
- A slot read through a stored pair (`const t = useState(0)` then `t[0]`, `const t = [v, setV]`)
  is read off the array's elements, a reading the analysis does not prove (the array is an object
  a body may mutate): `stale-closure` reports such a capture as a Warning, never an Error, where
  the destructured `n` of the same program is an Error [#288](https://github.com/rboudrouss/reactant-analyzer/issues/288).
- The guard proofs assume a call over held inputs returns the same value on every run. The
  reads-kill does not: a write whose value crosses a call not known pure (see *Which calls are
  functions of their inputs* below) is read as a function of its inputs only when that value is
  one value, and one crossing any call only when it is no new reference; a reference versioned by
  what the write reads passes both
  [#218](https://github.com/rboudrouss/reactant-analyzer/issues/218),
  [#224](https://github.com/rboudrouss/reactant-analyzer/issues/224).
- **Library stores are slots the analysis does not own** (ADR-046), one cell per library
  (ADR-051, [#539](https://github.com/rboudrouss/reactant-analyzer/issues/539)): the URL, SWR's
  cache, TanStack Query's client, not yet one per key of a cache
  [#556](https://github.com/rboudrouss/reactant-analyzer/issues/556). A write of the URL or of a
  TanStack client moves every cell, since the library runs program code the analysis does not
  place (a route's loader, a remounted page, a client's default callbacks), and so does a write
  of SWR's cache in a program that reaches `SWRConfig`; a render that writes a cell is an edge
  from every cell its component or an ancestor reads. Assumed: code the analysis does not see
  calls the program back on its own events or when the program re-renders it, never on a write of
  a cell it watches behind the program's back. A held router hook result
  (`useSearchParams`, `useParams`, `usePathname`, `useLocation`, `useMatch`) is a read of the
  URL, and a cache library's held value a read of its library's cell [#296](https://github.com/rboudrouss/reactant-analyzer/issues/296):
  SWR's `data` and `error` (`useSWR`, `useSWRImmutable`, `useSWRInfinite`, `useSWRMutation`),
  TanStack Query's (`useQuery`, `useSuspenseQuery`, the infinite queries, `useMutation`), each
  with its hook's arguments' sources. Not held, read as possibly new at any render: the result
  object itself, SWR's `isLoading` and `isValidating` and TanStack's status flags (not claimed
  stable), a value at a call whose options may carry `fallbackData`, `fallback` or `use` (SWR) or
  `select` or `placeholderData` (TanStack) — an option the analysis cannot read counts as one: a
  prop, a call of code it does not follow, a name of a module or an import that is no function of
  the program; a program helper's return, `queryOptions(…)` (its argument), a spread or a member
  of a literal (a parameter's default) are read — and
  every SWR value in a program that imports or re-exports `SWRConfig` or the package's namespace.
  Assumed: a response from the network is an event from outside, which no loop of the program's
  own needs; a TanStack client's default options hold the same functions across renders (a client
  built in a render writes the store); SWR's devtools middleware (`window.__SWR_DEVTOOLS_USE__`)
  hands back the hook's value. A visible mover is a write of the
  slot, in every phase but a handler: a call through what a
  summary names a store writer, under any name the bindings reach — a navigator
  (`useNavigate()`'s result, `router.push`/`replace`, the setter of react-router's
  `useSearchParams` tuple) or a library's mutator (SWR's `mutate` off `useSWR`,
  `useSWRImmutable`, `useSWRInfinite` and `useSWRConfig`, its `setSize` and `trigger`, and the
  package's own `mutate` export, read off the file's named imports, `useSWRConfig()`'s `cache`,
  `useSWRMutation`'s `reset`;
  TanStack Query's `QueryClient` cache writes, its caches and default options, a query's `refetch`
  and page fetches, a mutation's `mutate`, `mutateAsync` and `reset`, a client's cache writes by
  method name off any receiver and `clear()` off a client no scope of the component binds, and
  `new QueryClient()`) — `history.*`, `location.assign`, a write to
  `location`, a bare `navigate()`/`redirect()`, a `<Navigate/>`. A component whose render reads a
  held value, or calls a library hook that reads the store (`useSWR` and its variants, TanStack's
  queries, `useMutation`, `useIsFetching`, `useIsMutating`), re-renders on a write of it and hands
  its children new props. An effect on a
  held value that navigates, or on a library's value that calls its mutator, is a possible loop,
  a Warning, never an Error [#298](https://github.com/rboudrouss/reactant-analyzer/issues/298),
  [#499](https://github.com/rboudrouss/reactant-analyzer/issues/499); a write its own guard stops
  (`if (!data) mutate(x)`) or one of an equal value keeps the Warning, since a store write is
  never killed. Assumed: any other call the analysis cannot see into does not write the store —
  jotai's setters (`useAtom`'s, `useSetAtom`, `useStore().set`), react-redux's `dispatch` and a
  zustand store's `setState` and actions, which wait for atoms and stores to be cells of their own
  ([#512](https://github.com/rboudrouss/reactant-analyzer/issues/512): declared as writers of the
  one store slot, jotai's setters cost +221 rows on twenty, effects that read one atom and write
  another; `useDispatch` is not registered and `useSelector` is an unknown hook, an Info that
  withholds the green tick, as zustand's `useStore` is), Apollo's client and hooks (unknown too), a mutator read off a namespace import
  (`import * as swr from "swr"`) or re-exported through a program file, a package's function
  that calls one [#509](https://github.com/rboudrouss/reactant-analyzer/issues/509) — and neither
  does a router object handed down as a
  prop; the convergence proof reads a held value as holding still across the loop when no body
  writes the store and its hook's arguments hold
  [#161](https://github.com/rboudrouss/reactant-analyzer/issues/161). Still missed: a loop through
  the store and a render alone (`navigate(…)` in a render body, no effect), outside the churn graph
  like `setter-in-render`'s; a state write in a callback the library runs on a fetch outcome
  (SWR's `onSuccess`), which no edge links to the store write that runs it
  [#552](https://github.com/rboudrouss/reactant-analyzer/issues/552); and a store write's effect
  on a child's props in the convergence and mount proofs, which read the props as holding across
  it. A store writer is a value, a setter of
  its cells: a call of it wherever the value goes (a prop, a closure a child runs, a ref, an
  object, a context value, a custom hook's return) is the store's write there, and one handed to
  code the analysis does not follow is that hand-over, as a state setter's is
  [#508](https://github.com/rboudrouss/reactant-analyzer/issues/508). Like a setter's, a writer
  stored in state by a lazy initializer (`useState(() => mutate)`) and called through the
  slot is not followed [#519](https://github.com/rboudrouss/reactant-analyzer/issues/519).
- It also assumes a `useMemo` or `useCallback` with an exact deps list over held values hands back
  its cached value. React documents the cache as a performance hint, not a guarantee: a React that
  dropped it would recompute a fresh value the proof reads as held
  [#188](https://github.com/rboudrouss/reactant-analyzer/issues/188).
- A child's mount-only effect is read as firing once when every element that mounts it sits
  outside closures, on every path or behind guards that hold still, without a `key` that moves,
  and its parent stays mounted in turn ([#213](https://github.com/rboudrouss/reactant-analyzer/issues/213)).
  "Its parent" is the component that builds the element: one it is handed to as `children`,
  which may remount it under a `key` or a wrapper of its own, is not read, a false negative
  [#489](https://github.com/rboudrouss/reactant-analyzer/issues/489).
  A child rendered from a `.map` callback (any closure) is read as remounting, the fail-closed
  side [#162](https://github.com/rboudrouss/reactant-analyzer/issues/162), and so is one a hook's
  body builds — a `useCallback`, a `useMemo`, a custom hook's own, which an element may take as
  its type (`const { XModal } = useXModal(); <XModal />`): a remount loop through a hook-returned
  component is claimed, and so is one whose type holds still (a false positive)
  [#411](https://github.com/rboudrouss/reactant-analyzer/issues/411). So is one an element
  the tree cannot place may mount: a component some module reads as a value (`c ? A : B`,
  `{ A }`, `[A]`, a lazy `import()`), one whose name several components share, every component
  of a file an element names under a definition the table does not resolve, one that renders
  itself [#313](https://github.com/rboudrouss/reactant-analyzer/issues/313). A component
  referenced only by code the analysis does not read (a file it skipped, a `require`) is still
  read as a root.
- A host element's `ref` is a layout effect of the component that builds the element
  [#412](https://github.com/rboudrouss/reactant-analyzer/issues/412): React DOM calls it with the
  node after a commit that mounts the element or hands it a `ref` that is not the last commit's
  (and the previous one with `null`, or its returned cleanup), so its deps are the `ref` — a
  literal or a closure the render builds is new at every render, a setter or a `useCallback` with
  held deps is not — and what holds the element mounted: the conditions above its block and the
  `key`s of the element and of the host elements around it. An element built in a closure, a
  hook's body or a component element's props (its children), or under a condition that reads more
  than names, has no deps (it may mount at any render). A `ref` a spread brings (`<input {...props}/>`,
  React 19's `ref` prop) is called too. Two limits, which a component element's mount shares
  above: an element built where it is unconditional but placed under a condition later
  (`const d = <div ref={setEl}/>; return c ? d : null`) or moved among siblings by an array
  built in steps is read as staying mounted; and a `ref` that is a name local to a closure (a
  `.map` callback's own binding) is not seen by the effect, which runs from the render's
  bindings — a literal there is read in place, as a handler's body is.
- `x.slice()` and `x.concat()` are proven fresh only when `x` can only be an object: on a string they
  return a primitive, so a receiver of unknown kind (a prop, a nullable value) leaves the result
  unknown [#22](https://github.com/rboudrouss/reactant-analyzer/issues/22).
- Intervals never hold `NaN`, so an arithmetic result that may be `NaN` is ⊤: every `/`, a `%` whose
  divisor may be zero (`i % items.length` with an unknown length), a `**` with a negative base or a
  negative exponent, and a `+`, `-` or `*` that may meet `∞ − ∞` or `0 × ∞` on operands widened
  to an infinite bound [#217](https://github.com/rboudrouss/reactant-analyzer/issues/217). `in` and `instanceof` are known to be booleans and nothing more
  [#73](https://github.com/rboudrouss/reactant-analyzer/issues/73).
- An object spread copies what the heap knows of its source: `{ ...opts }.foo` is `opts.foo`, and
  a spread of a value the heap does not place may overwrite every member before it, which stay
  possible. A spread of a value placed only in part (`...(c ? { f } : x)`, `x` any object) is
  both: what the placed objects hold, each member possibly anything as well
  [#363](https://github.com/rboudrouss/reactant-analyzer/issues/363) (a `null` side places
  nothing, #340). So does a JSX spread: a prop a component reads off a props object an element
  spread into (`<Leaf {...props} />`) is the spread object's member, or the element's own
  [#470](https://github.com/rboudrouss/reactant-analyzer/issues/470), the two joined whatever
  their order, though an attribute written after the spread replaces it in React
  [#473](https://github.com/rboudrouss/reactant-analyzer/issues/473). A computed key resolves when a literal spells it (`{ [1]: a }`, `o["k"]`) or, in a
  read or a destructuring, when its value is one string (`const { [k]: v } = o`); in an object
  literal it may be any member. Not modeled: an array entry past a spread (its index is ⊤)
  [#76](https://github.com/rboudrouss/reactant-analyzer/issues/76). A spread argument
  `f(...args)` is kept, marked: a parameter from it on may hold any entry of it or any later
  argument, and a callee the analysis does not see receives its entries as it receives an
  argument's. A setter held in a container handed to such a callee (`foo(arr)`, `foo([setN])`)
  is a possible write there, as the store already had it
  [#322](https://github.com/rboudrouss/reactant-analyzer/issues/322). A parameter's default is its value when the argument is omitted or
  `undefined`, as JavaScript stores it. An omitted argument is `undefined` in a hook's inlining
  only when every read of the hook in the run's files is a call the analysis inlines, in a
  component or in a hook itself so called, on no recursion (a direct `eval` reads every binding
  it can see, #501); any other parameter a call omits is
  unknown (#296).
- A getter or a setter of an object literal runs at every read or write of its member
  [#321](https://github.com/rboudrouss/reactant-analyzer/issues/321): where the heap places the
  object (a literal of the render, a memo's or a call's returned literal, a prop literal), the read
  is what the getter's runs returned, and a write runs the setter with the value. Its body also
  runs at an unknown time, since anything holding the object may read the member (a spread, a
  library): a write in it is a possible write of the render the literal is in, never an Error, and
  a spread's copy holds what the getter may return, a new object included. A read or a write the
  analysis evaluates is a call of the accessors it runs, in its own region and phase, wherever
  the accessor was defined [#337](https://github.com/rboudrouss/reactant-analyzer/issues/337):
  the call relation anchors it at its statement, since a member access has no id, so every
  access of one statement (or of statements at one position: a spliced copy's, or several a
  lowering gave none) runs every accessor any of them ran there, never placed (a Warning, never
  an Error). A member read off an object the heap does not place —
  a module binding, an instance of a class the analysis does not see, what unknown code returns —
  or a member a placed object does not hold (its
  prototype's) is a call the analysis cannot see when some accessor of the analysed files defines
  that name: a getter or setter of a literal or a class, a descriptor of `Object.defineProperty`
  and its kin, any name under a computed accessor key or a `Proxy` trap
  [#334](https://github.com/rboudrouss/reactant-analyzer/issues/334). Such a read may be a new
  value at any render (a Warning, never an Error) and the receiver escapes there: that accessor
  runs at the read with the receiver as `this`, so every setter and closure the receiver reaches
  is a possible write of the read's region, and so is what a write hands such a setter.
  That accessor may be module code too (a descriptor a module installs on `Object.prototype` at
  load), which may call what any module binding holds: every setter and closure the program stores
  in one is a possible write of the read's region as well
  [#372](https://github.com/rboudrouss/reactant-analyzer/issues/372). The names are
  program-wide: one getter named `length` in a test file makes every `x.length` off an unplaced
  value a possible change, a key no constant names (`xs[i]`) may be any accessor's unless it is
  known to be a number and no accessor's name spells one, and one `Proxy` (or computed accessor
  key) anywhere makes every name an accessor's in every component, whether or not its module is
  ever loaded with that component's: no narrowing by the import graph is sound, since a module
  nothing imports may be loaded beside it (a test setup file, a framework route) and an object
  reaches a render through a global or a store
  [#336](https://github.com/rboudrouss/reactant-analyzer/issues/336). Only the `length` of an
  array literal or a string is never an accessor's. A read off the props object of a child the
  analysis renders, or off a `useRef` object, both plain objects React builds, may run only an
  accessor a descriptor installs (on it or on `Object.prototype`, whatever the target, since the
  analysis does not know it) or one of a prototype the program sets: one descriptor installed
  under a name no constant spells (a polyfill looping over property names) makes every such read
  a possible call again (declaring
  [`plainObjectsRunNoAccessor`](usage.md#assumptions) takes that reading off, at the price of the
  loop through a getter on `Object.prototype`: an assumption, off by default and stated in the
  output, [ADR-048](adr/ADR-048-assumptions-are-configuration.md); declaring the files that share no
  realm with the app, [`foreignRealmFiles`](usage.md#foreignrealmfiles), takes their accessors out of
  what the other files' reads see, [#379](https://github.com/rboudrouss/reactant-analyzer/issues/379)). The props of a component no element of the analysis renders, the state
  and context values and a callback's arguments keep the program-wide reading. Not seen:
  a getter defined by code the analysis does not read (a library, a skipped file), which is still
  read as the receiver's member, a prototype set under a key no constant spells (`o[k] = p`) or
  by `Object.assign` from an object with an own `__proto__`, and a state setter kept by unseen
  code past the point it escaped and called later from an accessor or a method
  [#335](https://github.com/rboudrouss/reactant-analyzer/issues/335).
- **Classes.** A `new` of a class the program defines — in the body, at the top level of a module,
  or imported from one — runs its constructor with its arguments, on an instance placed at the
  `new` whose methods, accessors and field initializers are the class's bodies, `this` bound to the
  instance; a parent the program defines constructs the same instance through `super(…)`, and a
  constructor's `return` of an object is what the `new` evaluates to
  [#335](https://github.com/rboudrouss/reactant-analyzer/issues/335). A `new` of a `function`
  the heap places runs its body, `this` unbound (a `new` of an arrow, a method, an `async` function
  or a generator throws and runs nothing,
  [#540](https://github.com/rboudrouss/reactant-analyzer/issues/540)); a callee no
  name places (`new (make())()`) and a parent given by an expression (`extends make()`) are
  constructed as what they evaluate to; a `static {}` block runs where the class is defined
  [#530](https://github.com/rboudrouss/reactant-analyzer/issues/530). What stays as before:
  a `new` of a class the analysis does not see (a library's, a global's) is a new reference whose
  members are ⊤, handed its arguments [#311](https://github.com/rboudrouss/reactant-analyzer/issues/311);
  a class that extends one is open (any member) and that parent holds the instance; a static
  member called off a module's class (`K.create()`) is code the analysis does not run; a module
  class reached through a `let` binding or a name the component rebinds is not resolved. Every
  instance gets its own copy of the methods, so two `new`s of a class give `k1.run !== k2.run`
  where the language shares one function; a parent's constructor that calls a method the child
  overrides runs both bodies, and a method named like a mutating builtin (`set`, `add`, `push`)
  also reads as one on the instance. An accessor's body runs at an unknown time from where the
  instance is built, as an object literal's does (#321), and where a read or a write runs it
  [#337](https://github.com/rboudrouss/reactant-analyzer/issues/337).
- **`this`.** In a non-arrow function `this` is what the call binds it to
  [#338](https://github.com/rboudrouss/reactant-analyzer/issues/338): the receiver of a method call
  (`o.m()`, `o[k]()`), the object an accessor reads or writes, and
  anything for any other call — a plain call, a callback a builtin runs, an inlined utility, a run
  by code the analysis does not see; an arrow reads its enclosing function's. That last reading
  is sound because a plain call's `this` is `undefined` in a module and the global object in
  sloppy code, and what `call`, `apply`, `bind` or code the analysis does not see hand a function
  as `this` escaped there, and so does a receiver: a method call the analysis does not resolve to
  a body (a module function read as a member, a package's or a prop's method) hands that code
  its receiver as well as its arguments, and so does a method past the inlining budget that reads
  `this`, which runs later with `this` unknown
  [#340](https://github.com/rboudrouss/reactant-analyzer/issues/340) — a getter or a setter read or
  written past the budget too, which is handed the value written as well
  [#373](https://github.com/rboudrouss/reactant-analyzer/issues/373). Every setter and closure the
  receiver reaches is then a possible write there (a Warning, never an Error), React confirming
  it or not: a module function that only reads `this.k` off an object that also holds a setter
  is reported. The cost falls on objects whose methods read as code the analysis does not see
  although the program wrote them, an object that was itself handed to such code: its members
  may have been replaced there. A member an object literal the heap places does not hold reads
  `undefined`, its prototype being `Object.prototype`, unless that prototype may hold it: a member
  `Object.prototype` holds (`toString`, `valueOf`, `constructor`, …), a member some descriptor of
  the program names (an accessor or data, on any object, since the analysis does not know the
  target), a member of a literal the program makes a prototype, a member written on what may be
  `Object.prototype` (`Object.prototype.f = …`, `x.__proto__.f`, `Object.getPrototypeOf(x).f`,
  `x.constructor.prototype.f`), and any member once such a value is bound, passed or stored
  anywhere but a member access, a comparison or `Object.create`, or once the program sets a
  prototype that may be any object; a literal with a `__proto__:` member, one unseen code holds,
  one written under a key no constant names, a spread of what the heap does not place and a class's
  instance keep the open reading. `const { cb } = opts; cb?.(form)` with `cb` absent is then
  skipped, and so is `opts.cb?.(form)`: the test of a link, or of an `if`, that is no name is
  decided by its value, as a name's is by its narrowing (only `null` or `undefined` is nullish and
  falsy, only an object or a function neither); `opts.cb(form)` throws, and a call of a value that
  is only `null` or `undefined` runs no body, hands nothing over and writes nothing, its arguments
  still running [#340](https://github.com/rboudrouss/reactant-analyzer/issues/340). `Object` and
  `Reflect` are followed where they are spelled (or read as a member of that name,
  `globalThis.Object`) and read as a member access's object, a comparison's or a `typeof`'s
  operand or a callee, and their reflective functions where they are called: any other read
  (`const O = Object`, `const { defineProperty } = Object`, `Object[k]`, `f(Object)`, an export,
  `Object.defineProperty.bind(…)`) makes every member one `Object.prototype` may hold, for
  accessors too, in the whole program — one `register(Object)` in any analysed file is enough
  [#366](https://github.com/rboudrouss/reactant-analyzer/issues/366). Not seen: a library that
  extends `Object.prototype` (as for accessors, #336), and `Object` reached otherwise than by
  those spellings — as `x.constructor` (`({}).constructor` is `Object`), as `globalThis[k]`, or
  through `eval` or `Function` [#368](https://github.com/rboudrouss/reactant-analyzer/issues/368).
  Otherwise, once a member reads as code the analysis does not
  see, every later `form.m()` hands the object over again. What stays as
  before: a class's instance member keeps the instance as `this` wherever it is called
  (`const f = k.run; f()` too); `super` outside a class's instance member is opaque. A value
  written into an object the heap does not place — the global object, a parameter's member, what
  a call the analysis does not run returns — is handed there to code the analysis does not see,
  which may call it at any time: a setter or a closure written there is reported at the write (a
  Warning, never an Error), whether the program calls it back in the render or only from a
  handler [#339](https://github.com/rboudrouss/reactant-analyzer/issues/339). A function component that
  reads `this` reads a value that may change, so an effect reading it may get a `missing-deps`
  Warning for `this`.
- **Module bindings.** Every top-level binding of an analysed module is one slot shared by every
  render of every component [#335](https://github.com/rboudrouss/reactant-analyzer/issues/335):
  what a body stores there — the binding itself, or a member of the object it holds — joins
  into it, and escapes, since code the analysis does not see may read it. A call of module code
  the analysis does not run (a module object's method — but one of an object a program function
  made, which runs, #422 below —, a module class's static member, a utility
  called where it is not inlined, a function a binding holds), and a value called or handed on
  by a binding's name, may call anything any module binding holds, in its own phase; so may a
  read off a module binding that may run an accessor the analysis does not see (#337). The
  slots are one pool for such a call, whatever module it reads. What stays as before: the value
  a read of the binding binds, in a component other than the one that stored it, is not the
  setter, so an alias there (`const s = setter; s()`) is not followed; a name a component declares anywhere is its
  own, never the module's; a setter handed to code the analysis does not see, which that code
  keeps (a library, a module function storing its argument), still runs where it escaped.
- **Mount-coupled seeds.** `frozen-initial-state` drops to Info, hidden without `--info`, when every
  call site renders the consumer under a `key` built from the seeding prop, or under a guard built
  from it (`{msg && <Toast msg={msg}/>}`). Neither shape is a proof: a `msg` moving between two
  *truthy* values keeps the child mounted (`if (!data) return <Spinner/>` over refetched data), and
  an object `key` stringifies to a constant. The finding is downgraded, never deleted. The residual
  family, a caller that always remounts with a `key`, is [#136](https://github.com/rboudrouss/reactant-analyzer/issues/136).
  A guard on the feeding state itself (`switch (step.type)`), or one call site the feeder does not
  reach (a story passing constants), caps a proven freeze at Warning. So does a slot one write of
  which may run without an event, or store a name of the render: a sync the relation does not
  recognise (an opaque deps list, a dep computed from the prop, another prop the same slot moves,
  an unknown callee) is still a sync [#313](https://github.com/rboudrouss/reactant-analyzer/issues/313).
  And the Error needs one call site in the feeding component that keeps an instance mounted: no
  guard, no `key`, outside closures. A `key` or guard that happens to hold when the prop moves
  (`key={label.id}` over a rename) is a Warning, since whether it holds is a value no proof reads.
- **Per-call-site facts.** A child's result is its analysis under the join of every call site
  [#175](https://github.com/rboudrouss/reactant-analyzer/issues/175). The child is also
  re-analysed under each call site alone: a dep fresh through one parent is reported by
  `always-unstable-deps`, and re-runs its effect after every render for `infinite-loop` and
  `cross-component-infinite-loop`, at Warning, naming the parents
  [#237](https://github.com/rboudrouss/reactant-analyzer/issues/237). That re-analysis is one level
  deep: a dep fresh through a grandparent, handed down by a wrapper with one element
  (`<Inner {...props} />`), reads as the join. `missing-deps` asks whether a capture *may* change,
  which the join answers for every site at once.
- **Render cascades stop at what the analysis cannot see into.** `state-lifted-too-high` and
  `wasted-subtree-render` ([ADR-041](adr/ADR-041-render-dependence.md)) treat an element whose
  component does not resolve as a use, and never count it as wasted. That covers a library
  component. A `memo` child is read as its component [#64](https://github.com/rboudrouss/reactant-analyzer/issues/64):
  its bailout is not modelled, so it re-renders with its parent like any child, and
  `wasted-subtree-render` may count one whose props stay equal. A heavy library subtree next to a
  fast input goes unreported. A proven context's provider is followed to the consumers below it
  [#145](https://github.com/rboudrouss/reactant-analyzer/issues/145), but under it, such an element
  counts as a possible consumer. So does a component that reads a context through a custom hook,
  whatever context that is. A cascade through a context imported from a package still stops at
  the provider.
  A setter handed to a child is a trigger where it lands on a host element's handler, or on an
  `onX` prop of an element the analysis cannot see into. One passed under another name to such an
  element, called by the child outside any handler, or read from a context, is not a trigger.
- **A merge takes its condition, a field write under one does not.** A value a branch selects
  (`c ? a : b`, a `let` in an arm, a `return` the other side answers with its own) changes
  whenever `c` does, and reads so ([ADR-017](adr/ADR-017-versioned-stability.md), #197). A
  field written under a condition, `if (c) obj.f = x`, keeps the field's own trace: the
  container's identity is untouched and the field is not a name the rule can charge. A selection
  between primitives has no change component to carry `c`, so `const n = c ? 1 : 2` reads as a
  number and nothing more in the value domain
  [#203](https://github.com/rboudrouss/reactant-analyzer/issues/203). An effect's deps are read
  past that: a dep that may be a primitive re-runs the effect on any slot it is computed from
  (`[!on]`, `[n]` above), but a primitive prop the parent computes from its slot, or a written
  value, still carries no `c`. A condition the analysis cannot bound, a boolean prop or an opaque
  call, names no slot and so triggers no effect
  [#206](https://github.com/rboudrouss/reactant-analyzer/issues/206).
- **What an effect's deps can move without a slot.** An effect re-runs after every render when it
  has no deps array or a dep that is a new reference every render, and may when its deps argument
  is not a written array (a custom hook's parameter reads as the caller's argument, or its
  default when the call omits it, #230) or a dep reads a ref's contents some body can replace (#189, #201,
  #212) — for `[ref.current]` itself, compared by identity, only a reassignment of `current`
  that is no lazy init (`ref.current ??= new Map()`) or a ref handed to other code (#228) — a
  module binding some body of the program writes (`[cache.size]`), or the result of a
  call not known pure its value does not pin to one value: `[Math.random()]` and `[format(x)]`
  over an import may re-run the effect, a Warning on an effect that writes state, while
  `[JSON.stringify(filters)]` moves with `filters` alone
  [#224](https://github.com/rboudrouss/reactant-analyzer/issues/224). So may the result of a hook
  the analysis cannot see into, and a context value it cannot pin to its providers: either may be a
  new reference at every render (a package hook returning a fresh object per call loops), so
  `[useThing()]` or `[useContext(Ctx)]` is a possible re-run at every render, a Warning. A context
  only the program provides moves when a provider of it renders: with every slot and the props of
  each component that builds one, when that component calls no hook the analysis does not see
  into, reads no context and is reached from a root
  [#423](https://github.com/rboudrouss/reactant-analyzer/issues/423); with any slot of the provider,
  whichever member the dep reads. Only a
  hook summary that pins the result keeps it held: a router hook's held value is a read of the
  store, which re-runs the effect when a body writes it (see *Library stores* above,
  [#294](https://github.com/rboudrouss/reactant-analyzer/issues/294),
  [#298](https://github.com/rboudrouss/reactant-analyzer/issues/298)). So may a dep that is a new
  reference on one path and something else on another — `imported ?? {}`, `prop || []`,
  `c ? CONST : {}`, `memo ?? {}`, or a memo such a dep recomputes whose body allocates — though
  nothing it is computed from moved
  [#304](https://github.com/rboudrouss/reactant-analyzer/issues/304),
  [#444](https://github.com/rboudrouss/reactant-analyzer/issues/444), and an element read whose
  index or key may select such an element (`arr[c ? 1 : 0]` over `[CONST, {}]`), off a name or
  directly off a literal
  [#307](https://github.com/rboudrouss/reactant-analyzer/issues/307). A callback that only
  names the ref or the binding in its body does not read it: its identity moves with its deps list
  [#227](https://github.com/rboudrouss/reactant-analyzer/issues/227). A dep that moves for another
  reason reads as held: a module binding written only behind a call the analysis cannot see into.
- **Which calls are functions of their inputs.** A call computes the same content from the same
  inputs when its callee is a builtin the engine names — `JSON.stringify`/`parse`, `String`,
  `Number`, `Object.keys`, `Array.isArray`, `Math.*` but `random`, and the methods of a receiver
  whose kind it knows from a literal, a constructor, another such call or a router's
  `useSearchParams`: a string's `trim` or `split`, an array's `join` or `filter`, a `new Date(x)`'s
  `getTime`, a `URLSearchParams`' `get` — and a function a builtin runs is a closure whose own calls
  are such. A utility the analysis resolves is inlined, so its own calls are what is read.
  Everything else may differ: `Date.now()`, `new Date()`, `performance.now()`, `crypto.*`,
  `Symbol()`, an import, a local closure, a method on a receiver of unknown kind
  (`value.startsAt.getTime()` on a prop, `form.watch("x")`). A global is recognised by name when nothing in its module binds it,
  and the conversions a builtin makes on an object argument (`toString`, `toJSON`) are taken as
  deterministic: a statement about the content they compute, not about the closures they run,
  which run where the conversion is (#360, above). Whether the result is a new reference is the value's question, so `find`, `at`,
  `reduce` and `Map.get` are left out [#224](https://github.com/rboudrouss/reactant-analyzer/issues/224).

## Why reactant may warn wrongly (false positives)

Every entry here is Warning or below by construction. A false positive never
carries an Error.

- **`missing-deps`** on a deliberately omitted unstable callback in a mount-only or trigger-keyed
  effect [#32](https://github.com/rboudrouss/reactant-analyzer/issues/32); on a conditionally re-bound closure (`let cb = a ? f : g`)
  [#35](https://github.com/rboudrouss/reactant-analyzer/issues/35).
- **Module-level constants** read as ⊤ when the initializer is a call (`const X = f()`)
  [#34](https://github.com/rboudrouss/reactant-analyzer/issues/34), or when it is imported from another file [#36](https://github.com/rboudrouss/reactant-analyzer/issues/36).
- **`useReducer`**: a `dispatch` stores what the reducer returns, and the reducer runs in its own
  scope, `(state, action)` bound and every other name ⊤. An action's members (`action.type`) are
  not read, so a reducer that returns its state on one action and a fresh object on another may
  store a fresh reference on every dispatch; a reducer the analysis cannot reach (a prop, an
  unresolved import) stores ⊤ [#170](https://github.com/rboudrouss/reactant-analyzer/issues/170).
- **`state-mutation`** on a DOM-typed prop whose type is imported from another file [#38](https://github.com/rboudrouss/reactant-analyzer/issues/38).
  It is an Error only when one run of one body mutates the slot's object and then hands it to the
  setter, each name certainly the slot's object (a render name bound to the read, a sole local
  binding, an updater's untouched parameter); a mutation and a set inside one statement, or a
  handler's local alias read from a closure nested in it, stay Warnings [#180](https://github.com/rboudrouss/reactant-analyzer/issues/180).
- **A dep that is a new reference on one path** (`x ?? {}`, `c ? CONST : {}`) is a possible re-run
  at every render even when the other path is always taken: a state the program only ever sets
  to an array (`v == null ? [] : v`), a package export that is never nullish, or a known builtin's
  result the value domain reads as an opaque value (`Math.max(a, b) ?? {}`,
  [#305](https://github.com/rboudrouss/reactant-analyzer/issues/305))
  [#304](https://github.com/rboudrouss/reactant-analyzer/issues/304). So is an element read under
  an index or a key no constant names when one element it may select is fresh, even when the key
  always selects a stable one: the key's values are not enumerated
  [#307](https://github.com/rboudrouss/reactant-analyzer/issues/307). And so is `JSON.parse(text)`
  when the text always encodes a primitive: its text is not read
  [#306](https://github.com/rboudrouss/reactant-analyzer/issues/306).
- **An array method off a receiver of unknown kind** — `items.map(f)`, `xs.filter(g)`,
  `s.split(",")` on a prop, a state value, a parameter or a hook's result — may be a new
  reference at every render, a possible re-run (Warning) with no `always-unstable-deps` row, even
  when the receiver is always an array and the loop certain: any object may have a method of
  that name, which may return its receiver (ts-results' `None.map`, an Immutable collection, the
  program's own class). The kind is known for an array literal, a builtin's new array
  (`Object.keys(o)`, `Array.from(x)`, an array method off a known array, `split` off a string), a
  string, and a name or a memo every value of which is one; a state slot's or a prop's is not,
  except a child's prop the analysis places at the literal its one parent passes, nor a name
  that may also be `null` or `undefined` (`(c ? [x] : undefined)?.map(f)`). An object
  whose own `map` the program defines still reads as possibly new, since the call is not
  resolved to its method; and the other way, an array whose `map` the program replaces (on
  the array or on `Array.prototype`) reads as the builtin's
  [#312](https://github.com/rboudrouss/reactant-analyzer/issues/312).
- **A direct `eval`** is not followed: a function that calls it is no utility the analysis
  runs, so what it is handed is handed over at its call, and at the `eval` itself every binding
  of the function bodies around it is handed over and, unless it is a `const`, may hold any
  value after it [#501](https://github.com/rboudrouss/reactant-analyzer/issues/501). A
  binding of the module scope is not handed over: what the code it runs does with a module
  function or an import goes unseen.
- **A closure reads a reassigned variable as any value the component gives that name.** What a
  closure reads through a captured name is its value at the closure's creation joined with every
  value a later statement stores in the name, by whatever body ([#531](https://github.com/rboudrouss/reactant-analyzer/issues/531)).
  That cell is kept per name, not per binding, so an assignment to another binding of the same
  name in another body counts too; and a function literal handed to a callee that calls it at
  once (`items.map(x => …)`, an updater React runs eagerly) reads it the same way, as a closure
  called later would [#542](https://github.com/rboudrouss/reactant-analyzer/issues/542).
- **What two calls of one function make is one value.** A closure or an object is known by the
  literal that makes it. When several calls evaluate the literal (`const a = on(inc); const b =
  on(nop);`), what each was given is joined: calling `b` is reported as if it might run `inc`
  ([#553](https://github.com/rboudrouss/reactant-analyzer/issues/553)).
- **Optional chains** branch on every `?.` link that skips a call or an index, even when the left
  side is never nullish (`setN?.(x)`, a local function, a callback prop every parent passes): a
  write in the skipped part is a possible one, a Warning, not an Error
  [#301](https://github.com/rboudrouss/reactant-analyzer/issues/301).
- **The churn graph** keeps a cycle edge on a convergent slot when the proof cannot read what
  would settle it: a write site in another component, whose guards live in that component's
  bodies (the residual of [#39](https://github.com/rboudrouss/reactant-analyzer/issues/39)); a
  guard over a custom hook's result the engine could not inline, or over a store hook's (jotai,
  Recoil), read as moving across the loop — only the router hooks are known to move on navigation
  alone [#161](https://github.com/rboudrouss/reactant-analyzer/issues/161); a reviving write whose
  once-per-request proof needs a flag the analyzer does not model as state — twenty's
  `WorkflowDiagramEffect.tsx:125` resets a jotai atom
  [#160](https://github.com/rboudrouss/reactant-analyzer/issues/160); and a write through a
  setter prop typed to take a primitive, whose ⊤ value reads as a possible fresh reference
  [#159](https://github.com/rboudrouss/reactant-analyzer/issues/159).
- **The churn graph warns unless a write is proven to settle.** The proofs are: the write stores
  the slot's own state read; it stores one value known in advance and nothing else moves the slot;
  it reads neither the slot nor what re-ran it; every write of the slot steps it one way into a
  finite interval; or a guard dies. So what reaches a fixed point any other way reads as a possible
  loop: a counter capped by `Math.min(x + 1, 10)`, an updater under a guard on the slot
  (`if (on) setOn((s) => !s)`, whose parameter is not read under the guard), a write of a value
  derived from the slot, a child writing back the parent's own value it received as a prop, a
  controlled input mirrored through two slots (`setLocal(value)`, then `onChange(local)`). Never an
  Error: the Error still needs a new reference stored on all paths
  [#157](https://github.com/rboudrouss/reactant-analyzer/issues/157), or every write of the
  slot moving it the same way by a nonzero integer from an integer start within ±2^50, an event
  handler's write included: a reset only a click runs is a possible loop, since code the analysis
  does not see may click (a computed `el[m]()`, a bound `click`, a library) in the step's own batch
  [#144](https://github.com/rboudrouss/reactant-analyzer/issues/144),
  [#280](https://github.com/rboudrouss/reactant-analyzer/issues/280),
  [#313](https://github.com/rboudrouss/reactant-analyzer/issues/313). Each proof reads only what
  it can certify: a slot read through a name bound to it on one arm only, or bound in any other
  body of the component (a closure, a hook body, a parameter), is not the slot, nor is it for
  `setter-in-render`'s adjust-during-render proof
  [#222](https://github.com/rboudrouss/reactant-analyzer/issues/222), [#231](https://github.com/rboudrouss/reactant-analyzer/issues/231);
  a relational guard `s !== t` settles only while `t` holds still
  [#209](https://github.com/rboudrouss/reactant-analyzer/issues/209); and a write that reads a slot
  its effect does not depend on keeps an edge from that slot, even when the read sits on an arm
  that never runs (`false ? s1 : 2`) [#204](https://github.com/rboudrouss/reactant-analyzer/issues/204).
- **A host `ref` is called with an unknown value** [#412](https://github.com/rboudrouss/reactant-analyzer/issues/412),
  the node React attaches or the `null` of a detach: one run per commit stands for both calls. So
  a fresh `ref={(node) => setEl(node)}` is a possible loop although React settles (the batch
  stores `null`, then the same node, and bails out), and so is a setter `ref` on an element a
  closure, a hook's body or a component element's children builds, which reads as remounting at
  every render (`items.map((i) => <li ref={setActive}/>)`).
- **A write in a closure reads what the closure binds as unknown.** In an IIFE, a helper, a
  callback, a timer or a cleanup, the closure's own locals and parameters, and the temps a `?:`,
  `??` or `&&` there lowers to, are ⊤ in the value the write stores; through a helper called by
  name, so is every name the calling body rebinds. `.then(() => setS(c ? 2 : 1))` is then a
  possible loop where it settles [#310](https://github.com/rboudrouss/reactant-analyzer/issues/310).
- **A write on a microtask the render schedules** — a promise reaction (`.then`, `.catch`,
  `.finally`), the rest of an `async` body after an `await`, `queueMicrotask`, in the render or a
  `useMemo` body, directly or in a function the analysis runs — is a `setter-in-render` (or
  `cross-setter-in-render`) Warning, unless it stores what the slot holds
  [#506](https://github.com/rboudrouss/reactant-analyzer/issues/506). Whether the promise is
  settled is not modelled: a reaction to one that settles later (`fetch(u).then(setData)`) runs
  on a later turn, a re-render at every response rather than a loop, and is reported the same.
  A timer's write is not (it runs on a later turn, never before the render can be the last),
  and a microtask code the analysis does not see schedules is that code's hand-over.
- **No promise and no iterator is modeled.** A call of a generator or an async function is a new
  object whose contents are unknown; what a `yield` or a `return` hands out, and what an `await`
  is given, is handed to code the analysis does not see, and an `await` is ⊤ or a new object.
  A setter a generator yields is then written with any value: `for (const x of gen()) setN(x)`
  over `function* gen() { yield 0; }` is a possible loop where it settles. An effect depending
  on an awaited value (through a prop of the component that awaits it) is a possible loop even
  where the `await` settles to the same object every time. A generator's body runs
  where it is called, as far as its consumer may drive it, so a write in it is never certain
  [#317](https://github.com/rboudrouss/reactant-analyzer/issues/317).
- **A value an input hands the component is new only when the parent renders.** A fresh dep or
  a fresh write is certain only where the component's own run allocates it (a literal, an
  element, an allocating builtin, a member a constant names of one, a memo over one, a name
  bound only to those); a prop, a context value or a hook result — through a destructuring
  default too — is a possible loop, a Warning, even when the parent does re-render at every
  commit. A default counts as allocated where the prop holds no reference
  [#309](https://github.com/rboudrouss/reactant-analyzer/issues/309), but not as a memo's
  dep: the memo recomputes at every render only on a dep allocated as a reference at every
  one, so a memo over a defaulted prop is a possible loop
  [#446](https://github.com/rboudrouss/reactant-analyzer/issues/446).
- **An effect loop is an Error only when nothing in the batch can undo it.** React re-renders on
  the last value a batch leaves in the slot, and the engine does not order the writes of one batch
  (two effects, a layout effect and the passive effects React flushes before its re-render, a
  `[]` effect at mount, a callback prop a child calls). So a fresh write proves the loop only when
  *every* write of its slot, program-wide, stores a new reference at each of the component's own
  renders. A prop, or a memo over props, is new at the parent's renders only, so it does not
  count. The component must also stay mounted: every parent renders it under guards and a `key`
  that hold. Anything else makes the loop a Warning, including real loops such as
  `setS(s); setS({})` in one effect, or a fresh write next to `onClick={() => setS(null)}`
  [#188](https://github.com/rboudrouss/reactant-analyzer/issues/188).
- **The churn graph is slot-granular where a program is member-granular.** The self-churn arm reads
  the member (`[data.name]` is not re-triggered by `setData(prev => ({...prev, slug}))`, and a guard
  on a member, `!sheet.leadId`, `s.n === 0` or a `const { n } = s`, is answered by the literal the
  write puts there, joined with what every in-place write into the slot's object stores at it —
  `s.ok = false` in any body of the component, through an alias, an updater's parameter or a
  mutating call; a written value that is no object literal answers nothing). An in-place write
  through a name the component's bindings do not tie to the slot (a callback's parameter, a
  child's prop, a call's result) is not seen, the escaped alias of
  [#23](https://github.com/rboudrouss/reactant-analyzer/issues/23) ([#252](https://github.com/rboudrouss/reactant-analyzer/issues/252)). The multi-effect graph
  cannot read the member: whether effect A's write into `y` changes a dep of effect B is a property of an edge
  *pair*, not of an edge. A direct spread, `setData({...data, slug})`, is likewise unproved, since
  `data` is the value captured at that render rather than the current one
  [precision-log](precision-log.md#2026-09-03-a-member-is-not-the-slot).
- **Deps declared as fields** (`[x?.locale]`) do not cover a truthiness test or a nullish default on
  the whole object. Kept deliberately, since the warning is sound and eslint-aligned
  [#40](https://github.com/rboudrouss/reactant-analyzer/issues/40).
- **`stale-closure`** treats any two-argument `on` or `addListener` (and any one-argument
  `subscribe`) as a long-lived registration [#42](https://github.com/rboudrouss/reactant-analyzer/issues/42). Such a match never reaches Error, and
  neither does a write back that is not on every path of the callback
  [#142](https://github.com/rboudrouss/reactant-analyzer/issues/142).
- **A dispatch of an event anywhere makes every listener of that event ⊤.** A listener (an
  `addEventListener` callback, a host element's `on*` prop, a package hook's listener) is
  event-only (no churn edge) only while no body of the program calls `dispatchEvent`, `emit` on a
  receiver, or an element method that fires events before it returns (`click()`, `focus()`,
  `blur()`, `requestSubmit()`) that may fire an event it hears: a dispatch runs the listeners
  before it returns, and which listener it reaches is a question of targets the analysis does not
  resolve (#219). The events are those the dispatch block below lists (a `focus()` fires the
  focus events and the blurred control's `change`, never `keydown`, `resize`, `scroll` or
  `storage`; a `click()` and a `requestSubmit()` what the HTML Standard fires before they return,
  below [#427](https://github.com/rboudrouss/reactant-analyzer/issues/427); a dispatched value
  any event), and a listener
  hears its literal or module-`const` name, any event otherwise
  [#422](https://github.com/rboudrouss/reactant-analyzer/issues/422). No target is read, so a
  `window` listener, or one on an element a package renders, is reached by every dispatch of its
  event. In such a program the fixpoint runs every listener a dispatch may reach where it is
  registered, as it runs a timer callback, so the slot a listener writes moves with its writes, a
  listener passed by name included
  [#250](https://github.com/rboudrouss/reactant-analyzer/issues/250). A dispatch
  hidden in an opaque callee is not seen. A dispatching call runs, where it is made and as
  possible writes of that body, every listener of the program its event may reach
  [#277](https://github.com/rboudrouss/reactant-analyzer/issues/277),
  [#407](https://github.com/rboudrouss/reactant-analyzer/issues/407): every host element's `on*`
  prop whatever it holds, in any component (bubbling and capture reach ancestors, a ref handed
  down reaches a child's element), every spread of a host element's props — one listener of any
  event holding the `on*` members of the spread objects the analysis places, or everything the
  spread value holds when it does not place every member (an object a hook or a package returns,
  `{...rest}` of a component's props)
  [#430](https://github.com/rboudrouss/reactant-analyzer/issues/430) —, every `addEventListener`
  argument and every package hook argument timed as a listener. The target is resolved in one
  case: a `focus()` or `blur()` on
  `r.current`, where `r` is a `useRef` the component binds only to its own host elements
  (`ref={r}`, and otherwise only `r.current` reads). Its focus-side events then reach no leaf
  element (no child but text, no spread, no `children`) that is not one of those elements, as
  an event reaches only its target's propagation path; the blur side of a `focus()` still
  reaches every listener, since the element that held the focus may be any. Every other
  dispatch reaches the listeners of its event on every element: a component's ancestors are
  not computed, since code the analysis does not see (a package rendering `children`, a route
  table, MDX) may place any component above another. The event is: a listener hears what it is registered for (an
  `on*` prop the native events React DOM 19.3.1 runs it for — `onChange` hears `change`, `input`
  and a checkbox's `click` —, an `addEventListener` the strings its name argument surely is one
  of where it is evaluated: a literal, a module `const` of a string in its file or imported, a
  member of a module object constant the program cannot change, a hook's parameter its inlined
  call site passes such a value, any event for any other name — a `let`, a parameter of a body
  the analysis does not inline, a value computed at run time, an element of an array — a package
  hook's listener any event), and a dispatch fires the focus
  events and the blurred control's `change` for `focus()` and `blur()` (a focus move scrolls
  nothing synchronously: CSSOM View's scroll events are pending until the event loop updates the
  rendering), the one event a `dispatchEvent(new XEvent(name))` names, read as its listener's
  name is, and for `click()` or a
  dispatched `click` the `click` and what the activation behaviour of any element kind fires
  before it returns, the target's kind not being read (HTML Standard: `click()` fires one
  synthetic `click`, DOM's dispatch runs the activation target's behaviour after the listeners):
  a checkbox's or radio's `input` and `change`, a form submission's `invalid`, `submit` and
  `formdata`, a reset's `reset`, a command's `command`, a popover's or dialog's `beforetoggle`
  and `cancel`, a navigation's `navigate`, `navigateerror`, `abort`, `popstate`,
  `currententrychange` and `dispose`, and the focus events of a focus move; a `requestSubmit()`
  the submission's. A `toggle`, a dialog's `close`, a `hashchange`, a file input's `change` and a
  form's navigation are queued by the Standard, so they run at an event's time. One premise: the
  Standard leaves a `label`'s activation to the platform, whose engines click its control and may
  focus it. Any other event name (a key, a pointer, `resize`, `scroll`, `storage`) is fired by no
  click and no submission. The other DOM methods whose steps fire an event before they return
  are dispatches of their own events, matched by name on any receiver
  [#428](https://github.com/rboudrouss/reactant-analyzer/issues/428): `reset()` (`reset`),
  `submit()` (`formdata`, a dialog's `beforetoggle`, a focus move), `checkValidity()` /
  `reportValidity()` (`invalid`, a focus move), the popover methods and a dialog's `show()` /
  `showModal()` (`beforetoggle`, a focus move), `close()` / `requestClose()` (`beforetoggle`,
  `cancel`, a `CloseWatcher`'s `close`, `readystatechange`, a focus move), `abort()` (an
  `AbortSignal`'s `abort`, an `XMLHttpRequest`'s or a `FileReader`'s `readystatechange`, `abort`,
  `loadend`), `open()` / `send()` (an `XMLHttpRequest`'s `readystatechange`, `loadstart`, `load`,
  `loadend`), `write()` / `writeln()` (`readystatechange`), `stop()`, `print()`, `pushState()` /
  `replaceState()`, a `Location`'s `assign()` / `replace()` / `reload()`, the Navigation API's
  `navigate()` / `reload()` / `updateCurrentEntry()` (the navigation events above), and
  `execCommand()` (`beforeinput`, `input`, `copy`, `cut`, `paste`); a write of a `Location`
  member that navigates (`href`, `hash`, `search`, `pathname`, …, `window.location = …`) is a
  navigation too. A call is read by its name last: one the call relation resolves to program bodies
  runs them; one whose callee is a member a package's registry entry names, off the object that
  package's hook returned (next's `router.replace()`, react-hook-form's `form.reset()`, SWR's
  `mutate()`), is that package's documented member, no DOM method. A method is read by its name and its interface: a receiver the names show is the
  window, the document, its `location`, `history` or `navigation`, or `navigator` and what is
  read off it, runs only its own interface's method of that name (`window.open()` fires nothing in
  the document); any other receiver — a prop, a parameter, a value a package returns, a string
  the analysis cannot prove is one — may be any of them and runs every interface's. A write of a
  navigating member on any receiver but those is still read as a navigation (`url.pathname = …`
  on a `new URL()`). Each of these events is fired at a target of one kind — an element (every
  focus move, a form's, a control's, a popover's or a dialog's events, the editing commands'), the
  document (`document.open()` / `close()` / `write()`'s `readystatechange`), the window or an
  object reached from it (`print()`'s events; the navigation's `navigate`, `navigateerror`,
  `popstate`, `currententrychange`, `dispose`), another target (an `AbortSignal`'s or the
  navigation signal's `abort`, an `XMLHttpRequest`'s, a `FileReader`'s, a `CloseWatcher`'s
  events) — and reaches only the listeners on the objects of its path, which DOM's dispatch builds
  from the target up: an element's ancestors, the document and the window; the document's window;
  nothing past a window or another target. So a host element's `on*` prop, which React DOM runs
  from its root container, hears only what is fired at an element (and, at the document, only
  `onSelect`'s `selectionchange`); a `window.` or `document.` listener, what reaches that object; a
  listener on a receiver the analysis does not know (a ref, a parameter, a signal), every kind; a
  function handed to a package's component or hook as a listener, any event at any kind, since the
  package may register it on any target. A
  `dispatchEvent` fires at its receiver; `window`, `self`, `globalThis` and `document` are those
  objects only where nothing the call can see binds the name
  ([#428](https://github.com/rboudrouss/reactant-analyzer/issues/428)). Two readings stay coarser:
  whether some body of the program fires an event at all reads a `dispatchEvent`'s receiver as
  any kind, and the fixpoint's timing of a registered listener reads events, not kinds — sound,
  and a listener reached that way only by a `dispatchEvent` at another object is still claimed.
  A receiver surely no DOM object is none of these: a primitive literal, a
  template literal, a value the analysis knows is a string (`useId()`'s), a number or a boolean, or the
  language's `Object`, `String`, `Number`, `Boolean`, `JSON`, `Math` or `Reflect` read free, while
  no file binds that global or writes into it (`"…".replace()`, `Object.assign()`); a string the
  analysis does not know is one (a translation, a prop) still counts. Whether some body fires a
  listener's event at all is read off the spelling, before any value is known: there a name bound
  to a string still counts. A script a `document.write()` runs is
  code the analysis does not see. Methods
  whose events the Standards queue — `select()`, a media element's `play()` / `pause()` /
  `load()`, `postMessage()`, a `WebSocket`'s `close()`, `scrollIntoView()`, `requestFullscreen()`,
  an `Animation`'s `finish()`, `history.back()` — fire nothing before they return; their
  listeners then run on a later turn, which the analysis reads as an event's time: a loop through
  such a queued event is not claimed
  [#431](https://github.com/rboudrouss/reactant-analyzer/issues/431). React DOM's
  `onChange` table rests on one premise: the engine has the `input` event, which every engine
  React 19 supports has (React DOM takes a polyfill path that runs `onChange` on focus moves and
  keys only where it lacks it). A blurred control's `change` never runs `onChange`: React DOM
  takes a `change` only when the value differs from the one the edit's `input` events already
  recorded. A call the analysis resolves to program bodies alone (a method of an object the
  program builds, named `emit` or `focus`) is no dispatch: it fires events only through a
  dispatch in those bodies, which the walk follows; a method of a module object, which the
  analysis does not run, stays one. A module object a program function made is run: `const X =
  f(…)`, `f` a function of the same file every return of which is an object literal (no spread,
  accessor or computed key), is that literal, its methods the literal's functions closing over
  `f`'s own names, which hold any value, and reading the other bindings of `f`'s file as that
  file binds them, wherever `X` is imported, so `X.m(…)` runs `m`'s body and a dispatch there is seen
  where `X.m` is called [#422](https://github.com/rboudrouss/reactant-analyzer/issues/422). This
  holds only where the program cannot have changed the object, read by the names it is used
  under: no write rooted at `X` or at an import of it, `X` never read as a value nor the receiver
  of a call of anything but one of its methods, no method reading `this` or assigning what it
  captures or a binding of its file, `f`'s own code building what the methods capture from builtins alone (no function
  but the methods, no call), nothing writing `f`, and no namespace of `X`'s file handed on.
  Anywhere else — an object a function of another file makes, a return through a local name
  (`const o = {…}; return o`), a member written as a name (`return { emit }`) — `X.m` stays a
  method of a module object. The writes one dispatching call's listeners make are judged
  one by one and reported as one row of that call, at the call, listing the setters (`dispatch`
  and `setters` in the JSON); an effect's call is one `cross-component-infinite-loop` row. A call
  in code handed to a callee the analysis does not see or does not follow ("sits in code handed
  to …") says the same ignorance as a setter handed there, and has its level (#507): an Info, a
  Warning for the program's code under `--warn-unfollowed-hand-overs`, counted with the
  hand-overs (one site per row, the setters its listeners may call); a call the render itself
  makes is a Warning, and an effect's call through such a callee stays `infinite-loop`'s. The
  program's test
  files are not read (`*.test.*`, `*.spec.*` are no source files to the walk), so a dispatch there
  makes nothing ⊤.
- **`cross-component-infinite-loop`'s arm over a parent's state** claims when an effect calls a
  setter of a parent whose state the analysis bounds no value of, and the effect's deps are not
  proven stable. It does not prove that a re-render of the parent re-runs the effect: its row
  names the deps not proven stable and why, and says that a loop needs that re-render to change
  one of them. It stays silent only when no dep can move with that re-render (each one changes
  with the child's own state, or with nothing) and nothing can remount the child: every element
  on its way up is written in its builder's output, handed at most to components whose render
  keeps its shape, and no component on that way renders again on the parent's write through a
  hook ([#483](https://github.com/rboudrouss/reactant-analyzer/issues/483)). A dep computed from
  a prop, read from a context, or that may change at any render keeps the row, and so does a
  child under a component that calls a library hook or reads the parent's context: dub's
  `useKeyboardShortcut` rows (an effect registering itself in its provider's state, deps from
  the consumer's props) stay false positives, and so may dub's `Combobox`
  (`useEffect(() => onSearchChange?.(search), [search])`) under such a component
  [#421](https://github.com/rboudrouss/reactant-analyzer/issues/421).
- **`frozen-initial-state`** still fires on a child remounted by machinery it cannot see: a dialog
  body unmounted by its library wrapper, a route that swaps the subtree [#136](https://github.com/rboudrouss/reactant-analyzer/issues/136).
- **`missing-deps`** asks whether a capture can go *stale*, so a read through a handle that never
  changes is silent even when the container around it does. `bag.ref.current`, where `bag` is rebuilt
  every render but `bag.ref` is a `useRef`, reads the live value and the rule says nothing. The
  neighbouring shape still fires and should: a `useCallback` whose own captures can change is a
  genuinely different function each time it is recreated, so a `[]` closure over it holds a stale one
  [precision-log](precision-log.md#2026-09-02-the-longest-stable-prefix).
- **A computed member access** (`theme.snackBar[variant].color`) hides the segments below the index
  but not the chain above it: the read is recorded as `theme.snackBar`, so a dep naming that handle
  covers it and a dep naming something below it does not. On the *dep* side a computed access
  declares nothing at all, since `[x.a[i]]` pins the element, not the container
  [precision-log](precision-log.md#2026-09-02-a-dynamic-index-hides-what-is-below-it-not-the-chain-above).
- **A deps entry that is not a plain path** (`[searchParams.get("sort")]`,
  `[excludedPayoutIds.join(",")]`) covers the reads occurring *only* inside it, because the deps array
  compares that expression's value itself. A **lossy** surrogate covers nothing:
  `[JSON.stringify(options)]` does not declare a read of `options`, since `options` can move while its
  serialization stands still [precision-log](precision-log.md#2026-09-02-a-dep-that-is-the-read).
- **A rename is resolved, a computation is not.** `const c = cond`, and the destructuring preamble
  `const { viewport } = ctx`, are renames, so the body's reads through them are recorded as reads of
  `cond.…`. An alias formed by a call (`const c = identity(x)`) or across a function boundary still
  reads the whole object, and a member dep will not cover it
  [precision-log](precision-log.md#2026-09-02-a-rename-is-not-a-read).
- **A finding names the object when the deps name nothing about it.** Three undeclared members of
  `settings` are one finding saying `settings`, not three. Where the deps do name members of a root,
  the uncovered ones are listed one by one
  [precision-log](precision-log.md#2026-09-02-a-rename-is-not-a-read).
- **A guarded write converges when the guard and the write name the same expression**
  (`if (scale < scaleForCurrentValue) setScale(scaleForCurrentValue)`, React's documented
  adjust-during-render pattern), including one hop into an object literal and through a rename. Two
  neighbouring shapes are not proved and still fire: a **disjunctive** guard
  (`if (!prev || prev !== next)`), and **arithmetic** on the compared value
  (`setIndex(Math.max(0, plans.length - 1))` under `index >= plans.length`)
  [#91](https://github.com/rboudrouss/reactant-analyzer/issues/91), [precision-log](precision-log.md#2026-09-02-a-write-that-settles-its-own-guard).
  The proof holds for a slot's sole render-pass write only — two settling writes of one slot can
  revive each other's guard — and reads a guard inside a callback the render runs synchronously
  (`[1].forEach(() => { if (n !== 1) setN(1); })`) in the env of the callback's run
  [#269](https://github.com/rboudrouss/reactant-analyzer/issues/269); a callback handed to a
  callee with no timing summary keeps its hand-over row. A render-phase update re-renders whatever
  it stores, so only a dead guard ends it, and an updater's guard is read under its return
  ([#443](https://github.com/rboudrouss/reactant-analyzer/issues/443)); any other argument the
  heap places at a closure (`c ? (p) => 0 : (p) => 0`, `fs[0]`, a prop where the parent's context
  places it), or that may be a setter, stores anything, since React calls it
  ([#455](https://github.com/rboudrouss/reactant-analyzer/issues/455)). The value domain's
  reference kind covers objects and functions alike, so a reference no site places — a prop in the
  child's own analysis, a call's result, a module `const`, a slot's read — is still read as the
  value stored, which is wrong when it is a function
  ([#458](https://github.com/rboudrouss/reactant-analyzer/issues/458)). The compared expression must hold across the
  passes: a literal, a prop, a slot no render write moves, or a builtin the purity table knows
  over those; a call of a function the analysis does not see (an import, a `RegExp`'s `exec`, a
  prop's method) keeps the Warning, and so does a name of a callback's own scope
  [#331](https://github.com/rboudrouss/reactant-analyzer/issues/331).
- **A library hook's per-member contract is a table, not an inference.** `useForm()`, `useRouter()`
  and SWR's `mutate` have their stable members listed by name. A member that is not listed reads ⊤, so
  a library that adds one, or a library with no entry at all, keeps firing. `formState`, `data` and
  `error` are excluded on purpose, being what those hooks exist to change
  [precision-log](precision-log.md#2026-09-03-a-library-contract-is-about-members).
- **A name imported from a package denotes that package's export.** That is the premise every
  registry summary stands on — React's hooks, the callback timing table, the store and router
  tables — and the hand-over level below too. A program that replaces an export breaks it: after
  `(React as any).useCallback = (f) => { f(); return f; }`, `React.useCallback(() => setS(s + 1), [])`
  loops in React and the analyzer still reads React's `useCallback`, reporting only `missing-deps`
  [#400](https://github.com/rboudrouss/reactant-analyzer/issues/400). The hand-over level fails
  closed on the one violation the program shows in plain sight, a write whose receiver is rooted at
  a package import, or at a module `const` aliasing a member of one (#404), that may install code
  there (below); the registry does not yet (#400). Neither sees an export replaced through any
  other alias of the import (`let e = ext; e.hook = f`, a parameter, an object's member, then
  `ext.hook(cb)`: React loops and the hand-over is an Info), through an object package code hands
  the program (a callback's parameter, a call's result), by another package, or by a reflective
  writer called under a name the program gave it (`const a = Object.assign; a(ext, src)`,
  `Object.assign.call(…)`, `Reflect.apply(Object.assign, …)`), or through a computed member
  whose first argument is a spread (`a[e](...t)`, which names no target)
  [#403](https://github.com/rboudrouss/reactant-analyzer/issues/403).
- **A global the builtin tables name is the language's builtin.** The timers, `addEventListener`,
  the in-cycle array methods, `Array.from`, the purity table and `Array.isArray`, which calls no
  code and keeps nothing of its argument (ECMA-262 §7.2.2: an argument it is handed is handed to
  no one, [#391](https://github.com/rboudrouss/reactant-analyzer/issues/391)), are recognised by
  name. A program that replaces one breaks that: after `window.setTimeout = (f) => f()`,
  `setTimeout(() => setS(s + 1))` loops in React and the analyzer reads the timer
  ([#408](https://github.com/rboudrouss/reactant-analyzer/issues/408)). `Array.isArray`'s model
  fails closed on what the program shows of `Array`: a binding of the name in any file and any
  scope, a write into it as a write into a package import counts (below), an assignment
  `Array = …`. A replacement through the global object (`globalThis.Array = …`) is not seen.
- **`cross-setter-in-render` is an Error only for a write that stores a new reference at every
  call.** React drops an update of another component's state that stores what its slot holds (the
  eager bailout), so a parent's setter called on every render with a primitive or a stable value is
  a Warning: the analysis does not tell that value from the slot's at the call
  ([#447](https://github.com/rboudrouss/reactant-analyzer/issues/447)). A component's own setter
  called in its render is an Error whatever it stores: a render-phase update has no such bailout.
- **`setter-in-render`** reports a setter that reaches a callee with no timing summary
  (`composeEventHandlers(a, cb)`, `@mantine/form`'s `form.watch(path, cb)`, a package's component,
  a builtin the analysis does not model, a getter it cannot place, and what a generator yields to
  the `for…of` that drives it, #317). ⊤ includes the render
  pass, so the row is sound and the wording says so: it never claims the setter was called in the
  render body, and it never reaches Error. **It is an Info, and whose code the setter goes to
  decides what the row says and what the option does** (#394 for a package's code, #480 for the
  program's, the user's decisions of 2026-11-24 and 2026-12-06, fail closed):
  - **Info, "package code the analysis does not see"**, behind `--info` (or `"info": true` in the
    config), only where every callee that receives the value at that site is provably a package's: a JSX element whose name the file
    imports from a specifier the resolver maps to no file (#389), or a member element of an import
    so (`<AlertDialogPrimitive.Root>`); a call or a `new` whose callee is a name imported so, or a
    chain of static members rooted at one (`runNow(cb)`, `kit.run(cb)`; a computed member such as
    `kit.list[0]` is not), read free and resolving to no program body; either through a module
    `const` whose initializer is nothing but such a chain (`const Dialog = DialogPrimitive.Root`,
    `const run = kit.run`), in its own file or imported from it directly or through barrels
    ([#404](https://github.com/rboudrouss/reactant-analyzer/issues/404); a `let` or `var`, a
    destructuring, a call such as `styled(X)` or `forwardRef(…)`, a conditional, a computed or
    optional member stay the program's, and a write into such an alias counts as a write into the
    package import); a JSX element whose name a scope binds to a `const` that chooses only among
    such names and strings (`const Comp = asChild ? Slot : "button"`, `const D = Pkg.Root` in a
    component, [#392](https://github.com/rboudrouss/reactant-analyzer/issues/392)), a write through
    such a `const` counting as one into the package import as well; the arguments of a hook the
    expansion left that is imported so (#254) — **unless the program writes into a package
    import.** That reading stands on the premise the registry stands on (the bullet above: a name
    imported from a package denotes that package's export), and fails closed on the one
    violation the program shows in plain sight: when some write anywhere in the program has a
    receiver rooted at a name its file imports from a package, and may install code there —
    `ext.hook = f`, `(Ns as any).Comp = Local`, `React.flag = c ? 1 : 2`, at any depth of member
    chain, through parentheses, TS assertions and `!`, as a member write of any operator but a
    plain `=` of a primitive literal under any key (a number, a string, a boolean, `null`,
    `undefined`, a template without substitutions, a negated number:
    `MotionGlobalConfig.skipAnimations = true`, `Client[FLAG] = true` install nothing), an update,
    a destructuring or `for … of` target — no callee is a package's and every
    hand-over is one to the program's code (below). So is a call of a reflective writer, known by the callee's last name on
    any receiver or as a bare name — `assign`, `defineProperty`, `defineProperties`,
    `setPrototypeOf`, `set`, a receiver's `__defineGetter__` / `__defineSetter__` (`Object.assign`,
    `O.assign` on an alias of `Object`, `assign` destructured off it) — whose target (the first
    argument, the receiver of the last two) is rooted at a package import and which is passed what
    it writes (without its source, value, descriptor, prototype or accessor it writes `undefined` or
    throws: `location.assign(Pkg.url)`, `map.set(Pkg.key, v)` install nothing), a call through a
    computed member whose key is no literal, which may name any writer, whose first argument is an
    expression rooted at a package import and which has a second (`O[k](ext, src)`), and a destructuring of
    `Object` or `Reflect` that binds a writer under another name (`const { assign: merge } =
    Object`). A name a parameter or a local binding of an enclosing function, block, `catch` or loop
    head shadows is not the import (`.forEach((path) => { path.node.x = y })` next to `import path
    from "path"`) [#403](https://github.com/rboudrouss/reactant-analyzer/issues/403). Module interop (CommonJS output, the oracle's
    esbuild) reads every import, a bare name and a namespace member included, as a member of the
    package's mutable exports object, which is why a bare name is no exception. The fact is
    program-wide and syntactic, over every file and its module scope; `--verbose` names the first
    such write. The message says "handed to package code the analysis does not see". That is a
    limit of the analysis, not a defect it found.
  - **Info, "code of the program the analysis does not follow"**, for every other hand-over, and a
    **Warning** ("handed to a callee with no timing summary", as before #480) when the run declares
    `--warn-unfollowed-hand-overs` (config: `warnUnfollowedHandOvers`, off by default, stated in
    the output): a builtin the analysis does not model (`bind`,
    `call`, `reduce`, `valueOf`, a conversion), a receiver handed at a member read or write, an
    accessor or an unplaced heap object (`Object.prototype`, `globalThis`), a module function or a
    package's function called as a literal's method, a body past the inlining budget, a generator's
    `yield`, a child the analysis does not resolve (an element value, an ambiguous name, a recursion
    cutoff, a program import that leads to no component), a callee that is a parameter, a prop, a
    member of a hook's result or any other value, a name a body rebinds, a function the program
    declares. Those are program code the analysis did not follow, a limit of the analysis: if that code
    runs the setter only from event handlers there is nothing to fix, and if it runs it during
    render the program loops, which is what the option shows. A hand-over row means exactly that
    the analysis does not run the code the setter goes to: a call in a body it runs — a program
    function an element renders by name, whatever its body
    ([#492](https://github.com/rboudrouss/reactant-analyzer/issues/492)), a closure it inlines, a
    prop's member a child it follows calls — is claimed where it is made, as that body's placed
    row ("called during render of …", a Warning or an Error whatever the option), and the site
    that handed it over keeps no row of its own. A site that hands one setter each way
    is two rows, one per kind, and a slot reached both ways is the program's. A dispatching call
    (`ref.current.focus()`) that sits in such code is a row of the same kind at the same level,
    "sits in code handed to …" (#507). A tsconfig alias the run could not load also maps to no file, so its imports
    read as a package's; the run then reports the alias as a blind spot.

  Without `--info` the human summary ends with "N setter(s) reached by code the analysis does not
  follow (M site(s), P of them in package code) … are not shown", and names the option; a run that
  shows nothing but hid Info rows does not print "no issues found": it says the analysis is not
  exhaustive and names what it met. The JSON's `summary.hidden_infos`, `hidden_hand_overs` and
  `hidden_hand_over_setters` count what was left out, `hidden_package_hand_overs` and
  `hidden_package_hand_over_setters` the package ones among them; `--fail-on warning` does not
  count Info rows (no Info sets the exit code: a hand-over to the program's code no longer fails a
  run unless the option is on, #480), and a per-rule level cannot raise them. A loop proven through any such callee stays a Warning — an effect that
  hands its own dep's setter to one (`useEffect(() => runNow(() => setN(n + 1)), [n])`) is
  `infinite-loop`'s Warning. A program React loops on whose only row is an Info hand-over (a
  package child that calls the prop from an effect) is not a silent miss: the oracle counts it
  `disclosed`, apart from `tp` and `fn` ([semantics.md](semantics.md) §5). One statement of a component that hands setters over is
  one row (`cross-setter-in-render` for a parent's), whatever the number of setters and parents it
  reaches: the message counts them and names the first three, the JSON's `setters` lists them all
  [#377](https://github.com/rboudrouss/reactant-analyzer/issues/377). react-hook-form's `handleSubmit` and `@mantine/form`'s
  `onSubmit` are narrowed because a member of a `useForm()` return is a *contract*, where a bare name
  would be a guess, and ADR-034 §2 allows narrowing off ⊤ only on the first. Three things keep it ⊤
  deliberately: a library with no table, a handler this body invokes itself, and a name bound more
  than once, since two forms inlined into one render body leave no way to say whose `handleSubmit` a
  call means [precision-log](precision-log.md#2026-09-03-a-wrapper-does-not-run-its-argument).
- **Declaring [`packagePropsRunOnEvents`](usage.md#packagepropsrunonevents)** (an assumption, off
  by default and stated in the output, [ADR-048](adr/ADR-048-assumptions-are-configuration.md))
  takes the hand-over to a package's *component* off where the value handed is a named prop's own
  function (a setter, a closure): it runs at an event's time, as a host `on*` prop does, and is a
  listener a dispatch of any event the program fires may reach. Its price is every loop through a
  package that calls such a prop from an effect or while it renders: vaul 1.1.2's uncontrolled
  `Drawer.Root` calls `onOpenChange` from an effect (`dist/index.mjs:463-506`), and so does any
  `useEffect(() => props.onChange(v))` and React's own `<Profiler onRender>` (after every commit); the oracle cases stating
  `assume=packagePropsRunOnEvents fn` are those loops, missed under the declaration. Not covered,
  whatever is declared: a `ref` (commit time, #412), `key`, `children` (a render prop is called
  while the package renders; a render prop under another name is the declaring user's to vouch
  for), a spread, a function held by a member of an object prop or an entry of an array prop, a
  package function's or a package hook's argument, any element of a program that may write code into
  a package import (#401's voiding fact), and program code the analysis does not resolve. What the
  covered closure's captures reach is covered with it (only a call of the closure runs it), so a
  function the package obtains by calling the prop — a render prop's result — is read as an
  event's too. A closure *returned* by a closure handed to package code, and allocated by that
  call, is not followed by the writer walk in either reading
  [#425](https://github.com/rboudrouss/reactant-analyzer/issues/425).
- **Declaring [`programEventsMissPackageHandlers`](usage.md#programeventsmisspackagehandlers)
  with it** (a second assumption, off by default; alone it changes nothing) takes such a prop out of
  the program's dispatch table: no event the program fires (`click()`, `focus()`,
  `requestSubmit()`, `dispatchEvent`, #407) runs it, so it is a handler of user events only. Its
  price is every loop through a package that the program's own events reach: a layer that closes on
  a focus outside it or an outside pointer event (radix's `DismissableLayer`, which listens for
  `focusin` and `pointerdown` on `document`, `@radix-ui/react-dismissable-layer` 1.1.11
  `dist/index.mjs:135-192`) while the program moves the focus or clicks, and a package that listens
  on an ancestor of a program element the program clicks (the oracle cases stating
  `assume=packagePropsRunOnEvents,programEventsMissPackageHandlers fn`). A write such a prop's
  closure hands to code the analysis does not follow is then claimed by no dispatch and is shown on
  its own, as a Warning.
- **A write in a `useMemo` body is a render write** [#249](https://github.com/rboudrouss/reactant-analyzer/issues/249),
  with the memo's re-run class. It is an Error only when the memo is called on every render, its
  body writes on every path, and it recomputes at every render: no deps array, or the written slot
  is an exact dep and every render-phase write of it stores a new reference. `setV(v + 1)` under
  `[v]` is a Warning, since nothing proves `v + 1` differs from `v`, and `setV(5)` under `[v]`
  settles. A memo with `[]` runs once per mount and is silent, and so is a `useCallback` body,
  which does not run during render. A guarded write in a memo body is a Warning: the
  adjust-during-render proof that settles a render write is not applied there.
- **Being a wrapper and being stable are two claims, and a table entry says them separately.**
  react-hook-form's `handleSubmit` is `useCallback`-backed; `@mantine/form`'s `onSubmit` is
  `(handler) => (event) => …`, rebuilt on every render. Both wrap, only one is stable, and the mantine
  entry says so: a wrapper claim never buys a member a stability nobody promised
  [precision-log](precision-log.md#2026-09-03-a-wrapper-is-not-necessarily-stable). The context hooks
  `@mantine/form`'s `createFormContext()` builds are user-named, so they cannot be keyed by package
  plus hook name and get no table at all.
- **A state slot that is never written** still reads `Versioned` rather than `Stable`, so a dep on it
  cannot be omitted. The domain has no "ever written" bit; `stale-closure` implements the syntactic
  half locally [#41](https://github.com/rboudrouss/reactant-analyzer/issues/41).
- **`same_tick`** reads mutually exclusive branch writes as co-executing once they sit in an inlined
  local helper, so a rule quantifying over same-tick writes fires on an if/else chain that can only
  take one arm [#123](https://github.com/rboudrouss/reactant-analyzer/issues/123).
- **Render dependence follows a write to a module binding by name only**
  ([ADR-041](adr/ADR-041-render-dependence.md) §2). A handler that writes a module-scope name
  beside a state (`cache.x = …`, `counter++`, `seen.add(k)`) is followed to every render that
  reads that name, in any file. A write or a read hidden behind a call the analysis cannot see into
  (a package's function, a utility past the inlining depth) stays unseen, so a
  render reading a binding only that way can be reported as unaffected by a write that changes it
  (the residue of [#147](https://github.com/rboudrouss/reactant-analyzer/issues/147)). Names match
  by spelling, so two files' unrelated `cache` bindings count as one: fewer findings, never a wrong
  one.
- **Trigger frequency is a ranking, not a proof.** `wasted-subtree-render` files an event as
  continuous from its name and the host element the handler lands on, with its literal `type`,
  followed down through the components it is handed to. For an element the analysis cannot see
  into, a hint in the component's name stands in (`Input`, `Textarea`, `Slider`…). A key
  handler that writes only behind a test of its event (`if (e.key === "Enter")`) is filed as
  discrete, whatever the test picks out (`if (e.shiftKey)` too). A state that
  holds only a few primitive values re-renders at the rate of its transitions, so it is filed as
  discrete however often it is written. A misfiled trigger changes whether a finding is shown by
  default (`continuousOnly`), never what the finding claims
  [#148](https://github.com/rboudrouss/reactant-analyzer/issues/148).
- **The assurance channel** (`verified:` lines under `--info`) is withheld per component rather than
  per (limit kind, check), so an unanalysed *child* costs the parent guarantees about its own body
  [#31](https://github.com/rboudrouss/reactant-analyzer/issues/31). This affects `--info` output only, never a diagnostic and never the exit code.

## Reading the output

**Three rules are off by default**: `missing-deps`, `always-unstable-deps` and
`lazy-init`. They still run, and the corpus measures them, but a default run
does not show them: each names a cause whose cost the run cannot see, mostly
reported by ESLint already. A clean run therefore says nothing about them.
Measured on the corpus at 7143def, 49 of the 381 `always-unstable-deps`
locations sit in a component where a consequence rule also fires; the other 332,
55 of them effects that re-run on every render, are visible only with the rule
on. A setter or a side effect in a `useState`/`useRef` argument is not hidden:
it is `side-effect-in-init`, on by default. A hook's arguments run in the
render body at every render, so a setter called in one (an init, a deps list,
a custom hook's argument) is also `setter-in-render` (#193); a lazy
initializer (`useState(() => …)`, `useReducer`'s third argument) runs at the
mount render only, so a write in it is a Warning, never an Error: React
settles on the second pass.

**A finding inside a shared hook is produced once per consuming component, and
reported once.** The rows are honest: each carries its own `component` and points
at the hook's line, so a hook used by 87 components genuinely produces the
finding 87 times. Across the corpus, 6,322 produced findings resolve to 1,170
distinct source locations, and the effect is worst on the codebases that factor
their hooks best.

Both reports group by `(rule, file, line, col, message)`, a loop row by its family in place of
its message (below). Each location is one
row naming the components it is reported through (`` [reported through `<A>`
and `<B>`] ``, `[reported through 87 components]` past three, listed under
`--trace`), at the strongest level any of them reports it. The human report
hides the components that add no new line and counts locations in the summary
with the row total as a `, N component attribution(s)` tail; the JSON row lists
them in `components` (schema v3). `--per-component` restores one row per
component, and `--fail-on` reads the per-component findings, so nothing about
which findings exist is affected [#129](https://github.com/rboudrouss/reactant-analyzer/issues/129),
[#271](https://github.com/rboudrouss/reactant-analyzer/issues/271).

**A loop row stands for every cycle through its effect.** The churn graph's Warning rows of one
rule and message family at one effect are one row: several cycles through an effect a hook
places in many components (dub's `use-media-query.ts:28`, one cycle through each of 34
callers), several states one effect writes. The message words the first cycle as a row of it
alone would, says the step of it the analysis could not prove ("Not proven: the write of `x`
at `f.tsx:12` is handed to package code the analysis does not see, …"), and names the next two
and counts the rest; the JSON's `cycles` lists every one with its steps, each with its own
unproven step and why, read off the engine's reason for the edge, and `--trace` prints them.
An Error keeps one row per proof; `--per-component` shows each component's own cycles; an
effect calling several parents' setters is one `cross-component-infinite-loop` row listing
them in `setters` [#421](https://github.com/rboudrouss/reactant-analyzer/issues/421).

**Every finding carries a position.** Lowering and the CFG splice mint statements
the source did not write: an `await` hoist, a ternary arm's temp, a spliced
parameter binding, a callee `return` rewritten into an assignment. Each such
statement binds a real source expression and takes its position. What the source
cannot name, a callee `return` rewritten into a binding, takes the call
site's position, because that is where an inlined statement executes. A hook
extracted from a `return` takes the position of that `return`. A finding
with no position of its own takes the first one its witness chain names
[#131](https://github.com/rboudrouss/reactant-analyzer/issues/131).

## Cross-file limits

Aliases declared only in `vite.config.*` or `next.config.*` (a `jsconfig.json`
is read where no `tsconfig.json` exists)
[#47](https://github.com/rboudrouss/reactant-analyzer/issues/47); a workspace package whose compiled entry
is not built from `src/<subpath>` (`twenty-sdk/front-component` comes from
`src/sdk/front-component`, named only in its `vite.config`) stays opaque
[#48](https://github.com/rboudrouss/reactant-analyzer/issues/48); re-export
chains beyond one level for components and utilities [#49](https://github.com/rboudrouss/reactant-analyzer/issues/49)
(a custom hook's import follows the chain to its end); a third-party hook re-exported under a
local alias [#50](https://github.com/rboudrouss/reactant-analyzer/issues/50). A module `const` binding a
hook name to React hooks (`const useIsoEffect = isBrowser ? useLayoutEffect : useEffect`) is read as
that hook only when every arm is one of React's effect hooks, which the IR lowers alike; any other
alias, a no-op arm included (`isBrowser ? useLayoutEffect : () => {}`), is a hook the analysis does
not see. A module `const` binding a hook name to what a call returns (`const useX = make(a)`) is the
closure the function returns, run as the hook's body, when the function is one of the program's —
the same file's, or another file's reached through an import and its re-exports (#342, #344) — and
every `return` of it hands back, directly or through names bound only to such values, a closure it
writes, a function of the program by name (its own body, called with the hook's arguments), or a
call of a function of the program (what that call may return, its parameters bound from the
call's arguments as below, up to three calls deep; a deeper or recursive chain fails closed)
(#383): the parameters hold the call's arguments (a name or a primitive as written, ⊤ for
anything else or a parameter some body reassigns; a name handed to a function of another file is
⊤ there, except at the module call itself, where it is the primitive the binding file's `const`
holds), a call of a parameter is a call of the hook its argument names, and every other local of
the function the closure reads is ⊤. A returned parameter, a returned call of a parameter or of a
package's function, and candidates written in two different files (a body reads one file's names)
leave a hook the analysis does not see; so does a hook bound to a call of a call's value
(zustand's curried `create<T>()(fn)`) [#386](https://github.com/rboudrouss/reactant-analyzer/issues/386).
When it may return one of several closures (#344), the
hook's body branches on ⊤ to each, a choice
made once per program run: every value is the join over the closures, so the correlation "the
same closure on every render" is lost (render 1 through one, render 2 through the other is
explored), a setter both closures call is not a write on every render (a Warning where one
closure alone would give an Error), a name a closure binds reads ⊤ where the other closures'
side meets it (an effect's guard on it is not proven: a possible loop where React settles), and
the choice reads as a condition of what the closures bind (`missing-deps` on a setter an effect
calls) [#384](https://github.com/rboudrouss/reactant-analyzer/issues/384); only
`conditional-hook` takes the closure a hook sits in as the one every render runs. zustand's own
`create` (`createState ? createImpl(createState) : createImpl`) is such a choice: a `useStore =
create(…)` of the program runs `createImpl`'s closure or `createImpl` itself, and a fact of the
closure alone (`always-unstable-deps` on a fresh selector) is lost to the join (#384). A package's
factory leaves a hook the analysis does not see (#51).
A body inlined from another file reads its free names as its own file binds them (#354): its
file's module `const`s, and those its file imports as below, ⊤ for any other name it imports. A
module `const` of a primitive literal is that value in its file and in every file importing it,
through barrels. A module `const` initialised by an object literal gives its members
[#419](https://github.com/rboudrouss/reactant-analyzer/issues/419): a static member chain off it (a
literal computed key too, a numeric one included) reads what the literal holds there — a primitive (a template without
substitutions, a negated number included), a string for a template with substitutions, a nested
object literal of the same shape —, read in its
file or in a file importing it by name, through barrels; a member written as the name of a
function of the program that reads no `this` (`show: showNotification`) is that function, run
where it is called through the constant, in its own file's bindings; a member that is any other
name, a function literal, an array or a call reads ⊤, as before. It falls back to ⊤ for the whole
constant when the literal has a spread, an accessor, a computed key or a `__proto__` member at any
depth, and when the program may change it: a write rooted at the name or at an import of it (a
namespace member included), in any file; an object of the literal (the constant, or a nested
object) read as a value (an argument, a right-hand side, a spread, a return, a JSX attribute, a
computed member with a non-literal key) or used as the receiver of a call, but of a member that is
such a function; the namespace object of
its file handed on (`import * as ns` read whole, `import()`, `export * as`). A primitive member
read as a value, or a string member's method called, hands on a copy. The scan follows scope: a
name a parameter or a declaration of an enclosing function, block, `catch`, `switch` or loop head
binds is that local, not the constant; a binding it does not read there (a `var` hoisted out of a
nested block) leaves the name the constant's (fail closed). A member the literal lacks
reads `undefined` unless `Object.prototype` may hold it (#340). The hooks it brings into the
component name the reducers and classes of the file they are written in, or one it imports (#356);
a name that file does not bind is a reducer or class the analysis does not see, and so is one the
component's render binds as a local, whatever the hook's file binds it to. A utility a custom hook
of any file calls, in its body or in its effects, memos and callbacks, is not spliced, but runs
where it is handed what code may call, resolved through the hook's file
[#358](https://github.com/rboudrouss/reactant-analyzer/issues/358). `node_modules` is never lowered, and the
`SummaryRegistry` is the supported extension point [#51](https://github.com/rboudrouss/reactant-analyzer/issues/51).

Utility splicing (a statement-level call inlined in place) runs once per
recursive utility [#53](https://github.com/rboudrouss/reactant-analyzer/issues/53), and has a global splice budget of 8; any
call of a utility handing it what code may call runs its body there, to the inlining depth
[#52](https://github.com/rboudrouss/reactant-analyzer/issues/52). Large
repositories do reach the budget, and the truncation is reported as `analysis-limit`
rather than passed over in silence. Neither handles default exports
[#55](https://github.com/rboudrouss/reactant-analyzer/issues/55); splicing handles no nested
closures [#56](https://github.com/rboudrouss/reactant-analyzer/issues/56), and a returned `FnLit`'s call site stays opaque
[#57](https://github.com/rboudrouss/reactant-analyzer/issues/57).

A component's identity is the file that defines it plus the name that file
exports it under, and nothing else — adding an unrelated file that happens to
share a name changes how a component is *shown* (`Name@file` tells the two
apart) but never which findings it has
([ADR-040](adr/ADR-040-component-identity-is-an-interned-id.md)).

A JSX callee is resolved through the scope at the element first, then through
the file that writes it, and only there. A name a scope binds — a parameter, a
destructured prop, a `const`, `let` or `var` (a `var` of a nested block
included), a function or class the body declares (before or after the element:
hoisting), a `catch` or loop binding, a module destructuring
(`const { Button } = ui`) — is that binding's value, never the file's import
or declaration of the same name, nor a same-named component of the program
[#392](https://github.com/rboudrouss/reactant-analyzer/issues/392); a member
name (`<ns.Item>`) follows its root. The element is every type the binding may
hold, joined. When the binding is a `const` whose initializer chooses (`?:`,
`||`, `??`, `&&`, through parentheses and TS assertions) among strings, names
and static member chains, those are the types, each name resolved where the
`const` is, in turn: a string is a host element (`asChild ? Slot : "button"`:
the package's `Slot` or a host button); a name is the element written in place
(`const Q = Quiet` renders `Quiet`; `const D = Pkg.Root` is the package's).
Anything else the binding holds — a parameter or a prop (`{ as: Comp }`), a
`let`, a call's result, a computed member (`item.icon`, `modals[k]`), a
function declared in the body — is evaluated where the element is: a value
that is only a string (a parent passing `as="button"`) is a host element, and
every other value, a closure the heap places included, is a child the analysis
does not see (below), never rendered as a component, and said so as an
`analysis-limit` on the component ("takes its type from a value"): its props
and the value itself are handed to code the analysis does not see, since React
calls the type in the render — a closure it holds (a component a custom hook
returns, capturing the hook's setter) runs at an unknown time, a render
included, as an unknown callee's argument does; the elements it builds are
the children of the component that renders it, with the props written there
(dub's `const { XModal } = useXModal(); <XModal />`). An element a custom
hook's body builds is the body of every component that calls the hook, so
the component it names is not also analysed as an entry point, whose pass
with unknown props would replace that result. What such a closure builds is
read as remounting at any of its runs, as a closure's elements are (below):
a type that is a new function at a render remounts its subtree, which the
analysis does not tell apart from one that holds still
[#411](https://github.com/rboudrouss/reactant-analyzer/issues/411). Not bound by any scope, a
name keeps the file's stamp: the file's own top-level declarations, then its
imports, alias included, followed through a barrel's re-exports to the
definition. A default import is the file's `export default` — the function,
class or name it is, the function in a `memo` / `forwardRef`, or a name
exported `as default` — never a binding the file exports under the importing
name; a default that is any other value (a call such as `connect(…)(X)`) is a
child the analysis does not resolve, and `export *` never forwards a default
[#494](https://github.com/rboudrouss/reactant-analyzer/issues/494). A hook, a utility, a
class, a module object or binding imported by default resolves the same way, and a name a
barrel or the file itself forwards under another name (`export { a as b }`) is the definition
it names; what the module graph does not reach is not resolved, never a same-named binding
[#495](https://github.com/rboudrouss/reactant-analyzer/issues/495). A name imported from a specifier the resolver cannot map (a
package, an unknown alias, a missing file) is that package's component, which
the analysis does not see — never a same-named component of the analysed
tree, whose body would run in its place
[#389](https://github.com/rboudrouss/reactant-analyzer/issues/389). Only a name
bound nowhere in the file, a global, falls back to the name, and only when
exactly one analysed file defines it. A member name of a program import
(`<UI.Button>`, a namespace import) is never resolved. The scopes are read off
the source as the language defines them; a JSX name is a host tag whatever
binds it exactly when the JSX transform reads it as a string: a plain name
whose first character is a lowercase ASCII letter, a name with a `-`, a
namespaced name `a:b`. Every other name — `<_Item/>`, `<$item/>`, a non-ASCII
first letter, any member name `<ns.item/>` — is a reference to its binding
[#410](https://github.com/rboudrouss/reactant-analyzer/issues/410).

Every other child is unanalysable, like any callee outside the run: a package's
component, an import that leads to no component the analysis holds (a value it
does not read as a component, a re-export it cannot follow), and a name
**several** analysed files define with nothing to say which is meant — rather
than the file that happens to sort first. Props and setters stop flowing into
it: they may be called at any time with anything, so the state they write is
unknown, and a write through one is a write of unknown timing, a render
included, which the loop rules read
[#325](https://github.com/rboudrouss/reactant-analyzer/issues/325);
cross-component findings through that reference are missed. The run says so,
as an `analysis-limit` on the parent (`--info`), and an explicit import from
the defining file resolves an ambiguous name
[#7](https://github.com/rboudrouss/reactant-analyzer/issues/7).

A custom hook call is resolved the same way, through its import and the
re-exports it leads through. A hook imported from a specifier the resolver
cannot map (a package, an unknown alias) is never bound to a same-named hook of
the analysed tree: it takes its `SummaryRegistry` entry, or stays opaque. Only a
call with no import at all falls back to the name, and only when exactly one
analysed file defines that hook; on a collision it stays opaque
([ADR-013](adr/ADR-013-cross-file-analysis.md),
[#226](https://github.com/rboudrouss/reactant-analyzer/issues/226), #389). A
member call (`api.useQuery()`) resolves through the import of its receiver
[#434](https://github.com/rboudrouss/reactant-analyzer/issues/434): a package's
binding or namespace, at the root of any member chain, is that package's hook,
a namespace import of a program file that file's export. A receiver no import
settles (a local or module object, a prop, `this`, a member of a program
file's named import, a name a scope binds over an import of that name) runs
the one program hook of that name or code the analysis does not see, a choice
made once per run: the body's own loops are reported, as Warnings, and its
result is joined with what unseen code may return, which the analysis does not
narrow even where the receiver surely holds that hook (`const api = { useLoop
}`) [#451](https://github.com/rboudrouss/reactant-analyzer/issues/451). A call
through such a receiver inside a hook value's body (#344) or an optional chain
(`api?.useX()`) still reads a same-named import as the receiver.

Discovery is the sole producer of analyzed files, so on a **narrowed** run
(`reactant check src/features`) an import resolved outside the named paths is
located and never read: the imported hook stays opaque and a finding belonging in
the named file can be missed [#138](https://github.com/rboudrouss/reactant-analyzer/issues/138). The run says so by name
(`unread-imports`), and `--follow-imports` closes over those edges. It is off by
default because naming a directory is a cheap way to look at one pattern, and the
closure routinely approaches the whole project. A whole-project run is unaffected,
since it already contains its own imports.

Discovery reads the tree's `.gitignore` files to decide which directories are
build output [#137](https://github.com/rboudrouss/reactant-analyzer/issues/137). The reader covers what real ignore files use
(anchoring, `!`, `*`, `**`, `?`, `[…]`, nearest file wins) but it is not git: a
pattern it cannot parse matches nothing, so the walk errs toward reading more. It
does not consult `.git/info/exclude` or the user's global excludes, and it stops
at the project root (`.git` or `package.json`), so a tree with neither falls back
to the `dist`, `build` and `.next` names.

The plugin interface takes synchronous traits only [#58](https://github.com/rboudrouss/reactant-analyzer/issues/58) and parses
every discovered file eagerly [#60](https://github.com/rboudrouss/reactant-analyzer/issues/60). Per-file import resolution is
available: `resolver::ScopedResolver` routes by the importing file and
`resolver::ChainResolver` tries several in order. See [plugins.md](plugins.md).

## What a pack can name in a body

Two relations reach into a body. `calls` enumerates every non-hook call in an
effect, memo, callback or handler body, with its callee, receiver and phase;
`render_calls` does the same for the render body. `reads` enumerates every read
site of a state slot, with its region and phase.

Both are **may** relations. The callee is a resolved binding, never a proof of
which host primitive runs, and a read the walk could not enter leaves no row.
Neither can mint an Error.

The `none` quantifier reads their absence, for rules like *acquires a resource
and releases none* or *no render-phase read of this slot*. It errs towards
firing, because a relation that under-enumerates makes it pass.

What they do not give: argument values [#67](https://github.com/rboudrouss/reactant-analyzer/issues/67), so an acquire cannot be
matched to the release of the *same* resource; an element-scoped quantifier over
`jsx_props`, so "a host element with a `value` prop and no `onChange`" is
unwritable; and any ordering or dominance query between two rows.

## Writing declarative packs (Tier A)

The rule catalogue in `tests/catalogue.rs` holds 22 entries and materializes
each one as a real pack rule. **21 of the 22 are expressible today**, and the
test proves it rather than asserting it. Run
`cargo test --test catalogue -- --nocapture` for the full report, including the
blocked entry.

The one blocked entry, `nullable-return-unguarded`, is excluded by design
[#101](https://github.com/rboudrouss/reactant-analyzer/issues/101): it needs guard dominance over nullable returns, which is a
type-flow question rather than a hook-semantics one.

Anchor identity rules on the `hook_origins` relation, which sees resolved and
inlined hooks alike. A `kind: "custom"` anchor sees only the hooks the engine
could *not* resolve, which is rarely what an identity rule means; the pack
validator warns when a rule written that way could move to `hook_origins`.

Two things still bound the vocabulary:

- Prop, provider-value and setter-argument positions carry no expression verdict
  [#67](https://github.com/rboudrouss/reactant-analyzer/issues/67).
- Tier A is single-anchor [#68](https://github.com/rboudrouss/reactant-analyzer/issues/68). In practice a whole-program relation
  can project onto the anchored component, which is how the churn-cycle and
  context-consumer rules avoid needing a second anchor.

The history of how the vocabulary grew lives in the ADRs, chiefly ADR-023 and
ADR-027 through ADR-034.

## Out of scope

Class components (`class X extends React.Component`): detection considers
top-level functions only, and a class is never a candidate, so it is not
analysed and the `✓` line says nothing about it. The engine models hooks, which
a class cannot call; `this.setState` and the lifecycle methods would be a second
model, which is not planned (#178, same footing as #63 and #65). A function is a
component when its name is one a JSX element may render by name (not a
lowercase ASCII first letter: `Item`, `_Item`, `$item`, #410) and its body
creates JSX anywhere, calls a hook outside a nested function, or carries a
component return type. Any other top-level function with such a name (not a
hook) is rendered where an element names it, whatever its body (`function
Beacon({ api }) { api.tick(); return null; }`): the analysis runs it there, as
the child of that element, and never on its own — never a root, never with
unknown props [#492](https://github.com/rboudrouss/reactant-analyzer/issues/492).
A function declared inside another one, or a lowercase-named one rendered
through an alias, is not followed: its element is a child the analysis does not
resolve. A top-level binding the program assigns (`=`, a
compound or logical assignment, `++`, a destructuring or `for … of` target,
in any function, where no inner scope binds the name) is not the function or
class it is initialised with: no component, hook, utility or class body,
through a wrapper or not, and its elements and calls are code the analysis
does not see. An assignment to a same-named local, a parameter or a `catch`
binding is that binding's
[#464](https://github.com/rboudrouss/reactant-analyzer/issues/464).

React's wrappers are followed [#64](https://github.com/rboudrouss/reactant-analyzer/issues/64):
a function written inside `memo(…)` or `forwardRef(…)` (nested ones too, `memo(forwardRef(…))`,
through parentheses and type assertions) is a component under its binding's name, whatever its
body, and `forwardRef`'s second parameter is the element's `ref` (`null` when none is passed),
the props it receives being without `ref` (`props.ref` is `undefined`, as in React). A
wrapper of a name (`const X = memo(Y)`, `export default forwardRef(Y)`) stands for `Y`, as a
re-export does: the file's own component, or the one `Y`'s import resolves; a `forwardRef` of an
imported name stands for nothing (the other file cannot know how `ref` reaches its function),
an unseen child. Only React's own
wrappers count — `memo` / `forwardRef` imported from `react`, or a member of a binding of
`react` (`React`, unbound, as the global); a program's or a package's function of that name is
not React's. Two approximations, each sound: `memo` is read as its component rendered with
every parent render (the bailout, and `areEqual`, are a skipped render, a sub-case — a loop the
memo breaks may still be a Warning); and the `Y` of `forwardRef(Y)` keeps its second parameter
unknown and reads `props.ref` as the element's `ref` or `undefined`, since it may also be
rendered on its own, where React passes `undefined` second and the `ref` as a prop. A
component analysed as a root has unknown props, `props.ref` included. Other higher-order components
(`styled(…)`, `React.lazy`, a library's `factory(…)`, `withX(…)`) are calls whose result the
analysis does not see: an element of one is an unseen child
[#325](https://github.com/rboudrouss/reactant-analyzer/issues/325).

Dynamic components (`const C = cond ? A : B; <C />`) [#63](https://github.com/rboudrouss/reactant-analyzer/issues/63);
anonymous default
exports, which get a generic name [#65](https://github.com/rboudrouss/reactant-analyzer/issues/65). Vite and the Next.js App
Router are built in (ADR-016, ADR-026); TanStack Router has no built-in plugin
[#66](https://github.com/rboudrouss/reactant-analyzer/issues/66), so see [plugins.md](plugins.md) for custom discovery in the
meantime.

Rules that would re-do eslint AST pattern-matching (raw exhaustive-deps,
rules-of-hooks, index-as-key, naming) are explicitly out of scope. Proposed
*semantic* rules that only abstract interpretation can catch: `stale-update`
[#61](https://github.com/rboudrouss/reactant-analyzer/issues/61) and `async-setState-race` [#62](https://github.com/rboudrouss/reactant-analyzer/issues/62).
