// oracle: react=converges
// #540: `new` of an arrow throws before its body runs.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y = 0;
    const F: any = () => { y = 2; };
    try { new F(); } catch { }
    if (y === 2) setN(c => c + 1);
  });
  return <div>{n}</div>;
}
