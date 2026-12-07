// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=disclosed
// A name bound to a spread of itself, handed to a callee that calls it. `run`
// is a body the analysis runs, handed the closure and nothing else (#485): the
// hand-over is at `runNow`, a package's function, an Info in both readings.
import { useState } from "react";
import { runNow } from "ext";

export function App() {
  const [n, setN] = useState(0);
  const run = (f: () => void) => {
    let hs: Array<() => void> = [f];
    hs = [...hs];
    runNow(...hs);
  };
  run(() => setN(n + 1));
  return <div>{n}</div>;
}
