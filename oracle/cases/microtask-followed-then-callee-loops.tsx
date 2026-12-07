// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #506: a promise reaction scheduled by a function the render calls.
import { useState } from "react";

function run(f: (v: number) => void) {
  Promise.resolve().then(() => f(Math.random()));
  return 1;
}

export function App() {
  const [n, setN] = useState(0);
  const r = 1 + run(setN);
  return <i>{n}{r}</i>;
}
