// oracle: react=loop
// oracle: default=tp
// #522: the destructuring writes `y`, then throws on `null.c`; the handler reads
// the write.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y: number = 1;
    let c: unknown;
    const src: { a: number; b: any } = { a: 2, b: null };
    try {
      ({ a: y, b: { c } } = src);
    } catch {
      if (y === 2) setN((k) => k + 1);
    }
    void c;
  });
  return <i>{n}</i>;
}
