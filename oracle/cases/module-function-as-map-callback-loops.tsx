// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #433. `map` calls the module function `bump` with the setter, which calls
// it in the render. The pass does not run a module function read as a value:
// what `map` passes it is handed over at the call.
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
