// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #485, the twin: the function handed to an array method by name calls the
// entry it is passed.
import { useState } from "react";

function callIt(f: () => void) {
  f();
}

export function App() {
  const [n, setN] = useState(0);
  [() => setN(n + 1)].forEach(callIt);
  return <div>{n}</div>;
}
