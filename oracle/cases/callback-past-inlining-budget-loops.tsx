// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #433. The innermost `forEach` sits past the inlining budget: its callback
// is not run there, so what `forEach` passes it, the setter, is handed over
// at the call. React calls `local(setN)` in the render.
import { useState } from "react";

type S = (f: (c: number) => number) => void;

export function App() {
  const [n, setN] = useState(0);
  const local = (s: S) => {
    s((c) => c + 1);
  };
  [0].forEach(() => [0].forEach(() => [0].forEach(() => [setN].forEach(local))));
  return <div>{n}</div>;
}
