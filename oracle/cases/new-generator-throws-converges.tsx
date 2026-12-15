// oracle: react=converges
// #540: `new` of a generator throws before its body runs.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y = 0;
    function* F() { y = 2; }
    try { new (F as any)(); } catch { }
    if (y === 2) setN(c => c + 1);
  });
  return <div>{n}</div>;
}
