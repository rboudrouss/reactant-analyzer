// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #485, the twin: a direct `eval` reads any name of its scope, the parameter
// included: the function is not closed, and its argument is handed over at
// the call.
import { useState } from "react";

function run(p: () => void) {
  eval("p()");
  return 1;
}

export function App() {
  const [n, setN] = useState(0);
  const a = 1 + run(() => setN(n + 1));
  return <div>{n}{a}</div>;
}
