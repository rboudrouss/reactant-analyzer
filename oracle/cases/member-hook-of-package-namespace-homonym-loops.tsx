// @file App.tsx
// oracle: react=loop
// #434. `lib.useFresh()` is the package's hook, a new object at every call:
// the effect re-runs at every commit. The program's own `useFresh`, which
// returns a constant, is not what the call runs.
import { useEffect, useState } from "react";
import * as lib from "ext";

export function App() {
  const [n, setN] = useState(0);
  const v = lib.useFresh();
  useEffect(() => {
    setN((x) => x + 1);
  }, [v]);
  return <div>{n}</div>;
}

// @file useFresh.ts
export function useFresh() {
  return 0;
}
