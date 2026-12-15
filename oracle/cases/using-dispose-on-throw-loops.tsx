// oracle: react=loop
// #530: a throw out of a block disposes of its `using` on the way.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y = 0; let go = false;
    const f = () => { using x: any = { [Symbol.dispose]() { if (go) y = 2; } }; go = true; throw 1; };
    try { f(); } catch { go = false; }
    if (y === 2) setN(c => c + 1);
  });
  return <div>{n}</div>;
}
