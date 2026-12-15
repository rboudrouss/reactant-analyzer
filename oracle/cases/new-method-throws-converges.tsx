// oracle: react=converges
// #540: `new` of a method throws before its body runs.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y = 0;
    const o: any = { m() { y = 2; } };
    try { new o.m(); } catch { }
    if (y === 2) setN(c => c + 1);
  });
  return <div>{n}</div>;
}
