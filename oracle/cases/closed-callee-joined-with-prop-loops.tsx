// oracle: react=loop
// #485, the twin: the callee is a function of the program or a prop the
// analysis does not see: not closed. React calls the function.
import { useState } from "react";

function run(g: () => void) {
  g();
  return 1;
}

export function App({ cb }: { cb?: (g: () => void) => number }) {
  const [n, setN] = useState(0);
  const g = cb ?? run;
  const a = 1 + g(() => setN(n + 1));
  return <div>{n}{a}</div>;
}
