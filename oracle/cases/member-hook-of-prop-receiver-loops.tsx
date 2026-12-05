// @file App.tsx
// oracle: react=loop
// #451. `hooks` is a prop: `hooks.useThing()` runs what the parent hands,
// here a hook returning a new object at every call, not the program's own
// `useThing`, which returns a constant. The effect re-runs at every commit.
import { useEffect, useState } from "react";
import { useFresh } from "./fresh";

function Child({ hooks }) {
  const [n, setN] = useState(0);
  const v = hooks.useThing();
  useEffect(() => {
    setN((x) => x + 1);
  }, [v]);
  return <div>{n}</div>;
}

export function App() {
  return <Child hooks={{ useThing: useFresh }} />;
}

// @file fresh.ts
export function useFresh() {
  return {};
}

// @file useThing.ts
export function useThing() {
  return 0;
}
