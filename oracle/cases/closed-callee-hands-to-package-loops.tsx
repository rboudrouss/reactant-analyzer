// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=disclosed
// #485, the twin: the function hands its argument to a package's function,
// which calls it. The hand-over is there, to the package (an Info in both
// readings), not at the call of the function the analysis runs.
import { useState } from "react";
import { runNow } from "ext";

function pass(p: () => void) {
  runNow(p);
  return 1;
}

export function App() {
  const [n, setN] = useState(0);
  const a = 1 + pass(() => setN(n + 1));
  return <div>{n}{a}</div>;
}
