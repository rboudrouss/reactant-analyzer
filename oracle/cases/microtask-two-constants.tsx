// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #506's twin: two microtasks the render schedules store two constants in
// turn; neither alone moves the slot after the first time, together they do.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  Promise.resolve().then(() => setN(1));
  Promise.resolve().then(() => setN(2));
  return <i>{n}</i>;
}
