// @file App.tsx
// oracle: react=loop
// #419. The same member compared with itself: the side that loops is taken
// at every render.
import { useState } from "react";

const MODES = { a: "a", b: "b" };

export function App() {
  const [n, setN] = useState(0);
  const mode: string = MODES.a;
  const same = mode === MODES.a;
  if (same) setN(n + 1);
  return <i>{n}</i>;
}
