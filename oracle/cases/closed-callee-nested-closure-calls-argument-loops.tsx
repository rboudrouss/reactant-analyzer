// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #485, the twin: the argument is called by a closure the function makes and
// calls.
import { useState } from "react";

function later(p: () => void) {
  const h = () => p();
  h();
  return 1;
}

export function App() {
  const [n, setN] = useState(0);
  const a = 1 + later(() => setN(n + 1));
  return <div>{n}{a}</div>;
}
