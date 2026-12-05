// @file App.tsx
// oracle: react=loop
// `outer` calls `inner`, then its own file's `other`, which bumps the state.
// The statement after the nested call is still `outer`'s: `other` is the one
// `util.ts` defines, not the component file's no-op of the same name.
import { useEffect, useState } from "react";
import { outer } from "./util";

function other(set: (f: (c: number) => number) => void) {
  return 0;
}

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    outer(setN);
  }, [n]);
  return <div>{n}</div>;
}

// @file util.ts
export function inner() {
  return 0;
}

function other(set: (f: (c: number) => number) => void) {
  set((c) => c + 1);
}

export function outer(set: (f: (c: number) => number) => void) {
  inner();
  other(set);
}
