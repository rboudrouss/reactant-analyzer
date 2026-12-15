# ADR-051: A store cell per library

- **Status**: Accepted
- **Date**: 2026-12-15
- **Fixes**: [#539](https://github.com/rboudrouss/reactant-analyzer/issues/539) (its first step)
- **Supersedes**: [ADR-046](ADR-046-library-stores-are-one-slot-the-analysis-does-not-own.md) §1

## Context

ADR-046 made every library store and the URL one slot: a write of SWR's cache was read as a
write of every `useSearchParams()`, and a navigation as a write of every query's `data`. On the
corpus of main a56e7e08, 215 of 3,279 rows go through that slot.

## Decision

1. **The store is a set of cells** (`StoreCells`), each a slot `(ComponentId::STORE, i)`: the
   URL (with what a router derives from it), SWR's cache, TanStack Query's client. The registry
   gives each held value, each hook that subscribes its component and each writer the cells it
   reads, subscribes to or writes. A form no summary places (`router.push` reached by name,
   `history.*`, `location`, `<Navigate/>`, a client method by name) writes every cell.
2. **A write moves the cells the library's code may reach through program code the analysis
   does not place** (`store::moved_by`, applied to a writer where the summary is applied): a
   navigation remounts what the router renders and runs loaders, `getInitialProps` and the
   instrumentation hook; a TanStack client runs the callbacks of its caches and default options,
   which a module may build; SWR runs those of `SWRConfig`. So a write of the URL or of a
   TanStack client is a write of every cell, and so is a write of SWR's cache in a program that
   reaches `SWRConfig`. Each claim is cited from the library's source at `moved_by`.
3. **A render carries a change from cell to cell**: a render or memo row that writes a cell gets
   an edge from every cell its component, or an ancestor, subscribes to, besides its slots and
   props. A cycle of such edges alone stays outside the graph, as the store's own change
   re-running a render that writes it did (ADR-046).
4. Every other reading of ADR-046 holds, per cell: a trigger row is live when its cell is
   written, the props node takes the written cells an ancestor subscribes to, and
   `Invariance::store_moves` still reads "some cell moves".

## Justification

A write of cell B changes a read of cell A only through program code the write runs: a
re-render of a component subscribed to B (its render, its effects, what it mounts, what it hands
to code the analysis does not see), the callbacks B's library runs, or a key computed from A,
which is already a source of the read. Re-renders are the graph's edges plus §3; a callback
handed to a hook or a writer call is walked where it is handed, in the render of a component
subscribed to B, so §3 carries it; the callbacks the walk does not place are §2.

## What is assumed

Code the analysis does not see subscribes to no store of the program: it calls a callback
handed to it on its own events or when the program re-renders it, not on a write of a cell it
reads behind the program's back. ADR-046 assumed it of writes; the one slot made it moot for
reads.

## Alternatives refused

- **Cells per key at once** (#539's second step, now
  [#556](https://github.com/rboudrouss/reactant-analyzer/issues/556)): it needs the classes of keys a call may name,
  a domain question of its own, and the cross-edges of this step first.
- **A hand-over of a writer as an edge from every cell**: closes the assumption above, but a
  router writer handed to a package element sits in most components, and the precision goes.
