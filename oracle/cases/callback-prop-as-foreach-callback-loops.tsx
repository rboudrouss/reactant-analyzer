// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #433. The child hands its own setter to `forEach` with a callback it got
// as a prop, a module function that calls it in the render. The parent's
// literal places the prop at the function, which runs there (#485).
import { useState } from "react";

type S = (f: (c: number) => number) => void;

function bump(set: S) {
  set((c) => c + 1);
}

function Child({ f }: { f: (s: S) => void }) {
  const [n, setN] = useState(0);
  [setN].forEach(f);
  return <div>{n}</div>;
}

export function App() {
  return <Child f={bump} />;
}
