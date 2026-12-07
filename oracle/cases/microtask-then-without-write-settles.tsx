// oracle: react=converges
// oracle: default=tn
// oracle: warnUnfollowedHandOvers=tn
// #506's twin: the promise reaction the render schedules writes nothing.
import { useState } from "react";

let seen = 0;

export function App() {
  const [n] = useState(0);
  Promise.resolve().then(() => {
    seen += 1;
  });
  return <i>{n}</i>;
}
