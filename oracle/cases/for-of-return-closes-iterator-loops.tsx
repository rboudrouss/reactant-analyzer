// oracle: react=loop
// #530: a `return` out of a `for…of` calls the iterator's `return`.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y = 0; let go = false;
    const it: any = { [Symbol.iterator]() { let i = 0; return { next() { i++;  return { value: 0, done: i > 1 }; }, return() { if (go) y = 2; return {}; } }; } };
    const f = () => { for (const _ of it) { go = true; return 1; } return 2; };
    f();
    if (y === 2) setN(c => c + 1);
  });
  return <div>{n}</div>;
}
