// oracle: react=loop
// #531: a compound assignment after the callback is created is a write of
// the variable it holds.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let go = 0;
    queueMicrotask(() => { if (go > 0) setN((c) => c + 1); });
    go += 1;
  });
  return <div>{n}</div>;
}
