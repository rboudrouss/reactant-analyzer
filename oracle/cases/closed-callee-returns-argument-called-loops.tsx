// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #485, the twin: the function returns its argument, which the caller calls,
// directly and through a member.
import { useState } from "react";

function id<T>(p: T): T {
  return p;
}

export function App() {
  const [n, setN] = useState(0);
  id(() => setN(n + 1))();
  id({ go: () => setN(n + 1) }).go();
  return <div>{n}</div>;
}
