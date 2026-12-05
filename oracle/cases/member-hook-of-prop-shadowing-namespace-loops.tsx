// @file App.tsx
// oracle: react=loop
// #451. The prop `h` shadows the namespace import `h`: `h.useQuiet()` runs
// what the parent hands, a hook returning a new object at every call, not
// `./hooks`'s export, which returns a constant.
import { useEffect, useState } from "react";
import * as h from "./hooks";

function Child({ h }) {
  const [n, setN] = useState(0);
  const v = h.useQuiet();
  useEffect(() => {
    setN((x) => x + 1);
  }, [v]);
  return <div>{n}</div>;
}

export function App() {
  h.useQuiet();
  return <Child h={{ useQuiet: () => ({}) }} />;
}

// @file hooks.ts
export function useQuiet() {
  return 0;
}
