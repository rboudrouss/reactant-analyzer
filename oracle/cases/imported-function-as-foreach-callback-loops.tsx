// @file App.tsx
// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #433. `forEach` calls a function of another file with the setter, which
// calls it in the render: the function runs there (#485).
import { useState } from "react";
import { bump } from "./bump";

export function App() {
  const [n, setN] = useState(0);
  [setN].forEach(bump);
  return <div>{n}</div>;
}

// @file bump.ts
type S = (f: (c: number) => number) => void;

export function bump(set: S) {
  set((c) => c + 1);
}
