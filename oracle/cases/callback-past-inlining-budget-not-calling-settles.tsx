// oracle: react=converges
// oracle: default=tn
// oracle: warnUnfollowedHandOvers=fp
// #433's neighbour. The callback past the inlining budget never calls the
// setter it is passed (a tolerated false positive).
import { useState } from "react";

type S = (f: (c: number) => number) => void;

export function App() {
  const [n, setN] = useState(0);
  const local = (_s: S) => 0;
  [0].forEach(() => [0].forEach(() => [0].forEach(() => [setN].forEach(local))));
  return <div>{n}</div>;
}
