// oracle: react=loop
// #531: a generator's `finally` runs on `return()`, after `go = true`.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y = 0;
    let go = false;
    function* f() { try { yield 1; } finally { if (go) y = 2; } }
    const i = f();
    i.next();
    go = true;
    i.return(1 as any);
    go = false;
    if (y === 2) setN((c) => c + 1);
  });
  return <div>{n}</div>;
}
