// oracle: react=loop
// #530: an array assignment iterates its right side, whose iterator writes
// the local the effect tests.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y = 1;
    let a: unknown;
    const it: any = {
      [Symbol.iterator]() {
        y = 2;
        return [1][Symbol.iterator]();
      },
    };
    [a] = it;
    void a;
    if (y === 2) setN((c) => c + 1);
  });
  return <div>{n}</div>;
}
