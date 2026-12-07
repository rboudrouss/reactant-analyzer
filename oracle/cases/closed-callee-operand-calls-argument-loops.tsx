// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #485, the twin: the function called in an operand calls its argument.
import { useState } from "react";

function run(g: () => void) {
  g();
  return 1;
}

export function App() {
  const [n, setN] = useState(0);
  const a = 1 + run(() => setN(n + 1));
  return <div>{n}{a}</div>;
}
