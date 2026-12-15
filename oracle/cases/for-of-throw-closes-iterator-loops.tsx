// oracle: react=loop
// #530: a throw out of a `for…of` calls the iterator's `return` before the
// handler runs.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y = 0; let go = false;
    const it: any = { [Symbol.iterator]() { let i = 0; return { next() { i++;  return { value: 0, done: i > 1 }; }, return() { if (go) y = 2; return {}; } }; } };
    try { for (const _ of it) { go = true; throw 1; } } catch { go = false; }
    if (y === 2) setN(c => c + 1);
  });
  return <div>{n}</div>;
}
