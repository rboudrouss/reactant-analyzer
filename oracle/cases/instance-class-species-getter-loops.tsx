// oracle: react=loop
// oracle: default=tp
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y: any = 1;
    class A extends Array {
      static get [Symbol.species]() {
        y = 2;
        return Array;
      }
    }
    new A().map((x) => x);
    if (y === 2) setN((c) => c + 1);
  });
  return <div>{n}</div>;
}
