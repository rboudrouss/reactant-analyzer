// @file App.tsx
// oracle: react=loop
// #434. `h.useThing()` is `./hooks`'s export, a new object at every call,
// whatever another file names `useThing`: the effect re-runs at every commit.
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
  return {};
}

// @file other.ts
export function useThing() {
  return 0;
}
