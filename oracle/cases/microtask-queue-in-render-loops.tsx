// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #506: `queueMicrotask` from the render.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  queueMicrotask(() => setN(Math.random()));
  return <i>{n}</i>;
}
