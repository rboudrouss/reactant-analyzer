// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #433. `map` calls the module function `bump` with the setter, which calls
// it in the render. The pass runs a module function read as a value on what
// `map` passes it (#485).
import { useState } from "react";

type S = (f: (c: number) => number) => void;

function bump(set: S) {
  set((c) => c + 1);
  return 0;
}

export function App() {
  const [n, setN] = useState(0);
  const r = [setN].map(bump);
  return <div>{n + r.length}</div>;
}
