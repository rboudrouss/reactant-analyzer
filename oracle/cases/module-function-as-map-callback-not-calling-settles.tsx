// oracle: react=converges
// oracle: default=tn
// oracle: warnUnfollowedHandOvers=tn
// #433's neighbour. The module function `map` calls never calls the setter
// it is passed. The pass runs it (#485): nothing is handed over.
import { useState } from "react";

type S = (f: (c: number) => number) => void;

function keep(_set: S) {
  return 0;
}

export function App() {
  const [n, setN] = useState(0);
  const r = [setN].map(keep);
  return <div>{n + r.length}</div>;
}
