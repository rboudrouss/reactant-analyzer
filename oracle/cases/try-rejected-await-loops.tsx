// oracle: react=loop
// oracle: default=tp
// #522: the awaited promise rejects after `y` was written; the handler reads the
// write.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    (async () => {
      let y: number = 1;
      try {
        y = 2;
        await Promise.reject(new Error("no"));
      } catch {
        if (y === 2) setN((c) => c + 1);
      }
    })();
  });
  return <i>{n}</i>;
}
