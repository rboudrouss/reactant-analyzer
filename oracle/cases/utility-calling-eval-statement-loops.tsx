// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// A function that calls `eval` directly is no utility the analysis follows:
// the code `eval` runs reads the parameter. Spliced as a statement, it lost
// its argument silently.
import { useState } from "react";

function run(p: () => void) {
  eval("p()");
  return 1;
}

export function App() {
  const [n, setN] = useState(0);
  const a = run(() => setN(n + 1));
  return <div>{n}{a}</div>;
}
