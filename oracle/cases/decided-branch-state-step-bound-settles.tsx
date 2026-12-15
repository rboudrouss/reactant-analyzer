// oracle: react=converges
// oracle: default=tn
// #544: `n + 1 < 1` is false while `n` is 0, and the write under it is what would move `n`.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    if (n + 1 < 1) setN((x) => x + 1);
  }, [n]);
  return <div>{n}</div>;
}
