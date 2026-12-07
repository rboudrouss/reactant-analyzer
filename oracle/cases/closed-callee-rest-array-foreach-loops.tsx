// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #435, the twin: a rest parameter is an array of the arguments, and the body
// calls each.
import { useState } from "react";

function all(...fs: Array<() => void>) {
  fs.forEach((f) => f());
  return fs.length;
}

export function App() {
  const [n, setN] = useState(0);
  const a = 1 + all(() => setN(n + 1));
  return <div>{n}{a}</div>;
}
