// oracle: react=loop
// #485, the twin: a recursive function of the program calls its argument at
// the bottom of the recursion, deeper than the inlining budget.
import { useState } from "react";

function down(p: () => void, k: number): number {
  if (k > 0) return down(p, k - 1);
  p();
  return 1;
}

export function App() {
  const [n, setN] = useState(0);
  const a = 1 + down(() => setN(n + 1), 5);
  return <div>{n}{a}</div>;
}
