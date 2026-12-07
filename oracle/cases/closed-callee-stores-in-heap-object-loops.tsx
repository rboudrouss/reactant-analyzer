// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #485, the twin: the function keeps its argument in an object the render
// calls a member of afterwards.
import { useState } from "react";

function keep(box: any, p: () => void) {
  box.f = p;
  return 1;
}

export function App() {
  const [n, setN] = useState(0);
  const box: any = {};
  const a = 1 + keep(box, () => setN(n + 1));
  box.f();
  return <div>{n}{a}</div>;
}
