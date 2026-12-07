// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #433. `forEach` calls the module `const` arrow with the setter, which calls
// it in the render: the arrow runs there (#485).
import { useState } from "react";

type S = (f: (c: number) => number) => void;

const bump = (set: S) => {
  set((c) => c + 1);
};

export function App() {
  const [n, setN] = useState(0);
  [setN].forEach(bump);
  return <div>{n}</div>;
}
