// oracle: react=loop
// #530: a `continue` disposes of the `using` of the iteration it leaves.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y = 0; let go = false;
    let k = 0;
    while (k < 2) { k++; using x: any = { [Symbol.dispose]() { if (go) y = 2; } }; if (k === 1) { go = true; continue; } }
    go = false;
    if (y === 2) setN(c => c + 1);
  });
  return <div>{n}</div>;
}
