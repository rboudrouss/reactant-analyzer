// oracle: react=converges
// oracle: default=tn
// oracle: warnUnfollowedHandOvers=tn
// #485: a function of the program that neither calls nor keeps its argument,
// called where the lowering does not splice it: an operand, a memo's concise
// return, a closure's body. Each was a hand-over to code not followed.
import { useMemo, useState } from "react";

function make(set: unknown) {
  return set ? 1 : 0;
}

export function App() {
  const [n, setN] = useState(0);
  const b = 1 + make(setN);
  const c = useMemo(() => make(setN), [n]);
  const f = () => make(setN);
  const d = f();
  return <div>{n}{b}{c}{d}</div>;
}
