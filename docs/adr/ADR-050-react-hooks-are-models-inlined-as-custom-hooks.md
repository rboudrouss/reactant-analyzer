# ADR-050: React's own hooks are custom hooks the analyzer ships

- **Status**: Accepted
- **Date**: 2026-12-15
- **Follows**: [ADR-046](ADR-046-library-stores-are-one-slot-the-analysis-does-not-own.md)

## Context

Outside the state, effect, memo and ref family, React's hooks were opaque custom hooks: their
values could be anything at any render, the functions they were given never ran, and every
component using one lost its passing checks (#496). A registry summary states what a hook hands
back, not what React calls, when, or how often, which is what a render loop rests on.

## Decision

1. **A hook of React's is a model**: a custom hook written in TSX from React's source
   (`src/registry/react_hooks/`), each cited by line. A call of the hook is inlined like a call of
   a program's custom hook, so arguments, defaults, destructuring, closures and deps need no
   second mechanism. `__react_*` names are values the analysis does not know.
2. **The model is not the program's code.** Its hook rows are `internal`, its spans are the
   call's, and the call keeps its own row, where rules of hooks read it. Only the rules about
   what a component does at run time, and the analysis limits, report a finding anchored on an
   internal row (`Rule::reads_models`).
3. **A model's own write claims a loop only with a proof.** `useSyncExternalStore`'s effects
   store what `getSnapshot` returns, and React renders again only when `Object.is` finds it new.
   A cycle made of such writes alone is reported only where the value may be an object the call
   builds (`store[id] ?? {}`), not where nothing is known of it; a cycle a write of the program closes (a snapshot read from the program's state,
   an effect on it that writes that state) is reported as any is. The rest is an `analysis-limit`
   Info, with the program's writes of the store.
4. `useImperativeHandle` is lowered to its layout effect instead, since that effect is the one
   the program writes: its deps are the call's, plus the ref.

## Consequences

- A new React hook is a few lines of TSX with its citations.
- A store read by `useSyncExternalStore` and written by the program's own code is not connected
  to it (the same holds for a store a custom hook subscribes to by hand).
