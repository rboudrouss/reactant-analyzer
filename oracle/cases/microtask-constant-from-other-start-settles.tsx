// oracle: react=converges
// oracle: default=tn
// oracle: warnUnfollowedHandOvers=tn
// #506's twin: the microtask stores one constant the state does not start
// with: one more render, then React drops the update.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(1);
  Promise.resolve().then(() => setN(0));
  return <i>{n}</i>;
}
