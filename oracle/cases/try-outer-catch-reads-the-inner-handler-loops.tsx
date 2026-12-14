// oracle: react=loop
// oracle: default=tp
// #522: the inner handler writes `y` and throws again; the outer handler reads
// the write.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y: number = 1;
    try {
      try {
        throw new Error("first");
      } catch {
        y = 2;
        throw new Error("second");
      }
    } catch {
      if (y === 2) setN((c) => c + 1);
    }
  });
  return <i>{n}</i>;
}
