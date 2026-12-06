// @file App.tsx
// oracle: react=converges
// `outer` calls `inner`, then its own file's `other`, which never calls the
// setter; the component file's `other` would, but `outer` does not reach it.
import { useEffect, useState } from "react";
import { outer } from "./util";

function other(set: (f: (c: number) => number) => void) {
  set((c) => c + 1);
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
  return 0;
}

export function outer(set: (f: (c: number) => number) => void) {
  inner();
  other(set);
}
