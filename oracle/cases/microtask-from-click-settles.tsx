// oracle: react=converges
// oracle: default=tn
// oracle: warnUnfollowedHandOvers=tn
// #506's twin: the microtask is scheduled from a click handler, not the
// render.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  return (
    <button onClick={() => Promise.resolve().then(() => setN(Math.random()))}>{n}</button>
  );
}
