// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #506: a promise reaction the render schedules runs before the render can
// be the last one; its write re-renders, and the render schedules the next.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  Promise.resolve().then(() => setN(Math.random()));
  return <i>{n}</i>;
}
