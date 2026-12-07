// oracle: react=converges
// oracle: default=tn
// oracle: warnUnfollowedHandOvers=tn
// #506's twin: a mount-only effect schedules the microtask once.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    Promise.resolve().then(() => setN(Math.random()));
  }, []);
  return <i>{n}</i>;
}
