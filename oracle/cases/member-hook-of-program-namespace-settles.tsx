// @file App.tsx
// oracle: react=converges
// #434's neighbour. `h.useThing()` is `./hooks`'s export, a constant: the
// effect runs once. Another file's `useThing` returns a new object.
import { useEffect, useState } from "react";
import * as h from "./hooks";

export function App() {
  const [n, setN] = useState(0);
  const v = h.useThing();
  useEffect(() => {
    setN((x) => x + 1);
  }, [v]);
  return <div>{n}</div>;
}

// @file hooks.ts
export function useThing() {
  return 0;
}

// @file other.ts
export function useThing() {
  return {};
}
