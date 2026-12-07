// oracle: react=converges
// oracle: default=tn
// oracle: warnUnfollowedHandOvers=tn
// #506's twin: the microtask stores what the state holds; React drops the
// update.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  Promise.resolve().then(() => setN(0));
  return <i>{n}</i>;
}
