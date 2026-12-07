// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #485, the twin: the function hands its argument to a builtin the value
// layer does not model (`bind`), which returns a function calling it; the
// caller calls that. The hand-over is at the inner call.
import { useState } from "react";

function bound(p: () => void) {
  return p.bind(null);
}

export function App() {
  const [n, setN] = useState(0);
  bound(() => setN(n + 1))();
  return <div>{n}</div>;
}
