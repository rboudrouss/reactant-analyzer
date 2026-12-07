// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #435, the twin: an argument past the parameters is read through
// `arguments`, and called.
import { useState } from "react";

function second(a: number) {
  arguments[1]();
  return a;
}

export function App() {
  const [n, setN] = useState(0);
  // @ts-expect-error an argument past the parameters
  const a = 1 + second(1, () => setN(n + 1));
  return <div>{n}{a}</div>;
}
