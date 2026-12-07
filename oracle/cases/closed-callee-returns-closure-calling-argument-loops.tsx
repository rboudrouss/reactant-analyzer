// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #485, the twin: the function returns a closure that calls its argument, and
// the caller calls that.
import { useState } from "react";

function wrap(p: () => void) {
  return () => p();
}

export function App() {
  const [n, setN] = useState(0);
  wrap(() => setN(n + 1))();
  return <div>{n}</div>;
}
