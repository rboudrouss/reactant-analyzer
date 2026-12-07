// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #485, the twin: a chain of functions of the program deeper than the
// inlining budget; the last one calls the argument. Past the budget the
// argument is handed over at the call the analysis does not run.
import { useState } from "react";

function a4(p: () => void) {
  p();
  return 1;
}
function a3(p: () => void) {
  return a4(p);
}
function a2(p: () => void) {
  return a3(p);
}
function a1(p: () => void) {
  return a2(p);
}

export function App() {
  const [n, setN] = useState(0);
  const a = 1 + a1(() => setN(n + 1));
  return <div>{n}{a}</div>;
}
