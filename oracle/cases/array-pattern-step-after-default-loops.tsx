// oracle: react=loop
// #530: an array pattern takes its second element after the default of the
// first ran.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y = 0; let go = false;
    const it: any = { [Symbol.iterator]() { return { next() { if (go) y = 2; return { value: undefined, done: false }; } }; } };
    const h = () => { go = true; return 1; };
    const [a = h(), b] = it; go = false;
    if (y === 2) setN(c => c + 1);
  });
  return <div>{n}</div>;
}
