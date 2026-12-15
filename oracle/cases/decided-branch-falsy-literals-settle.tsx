// oracle: react=converges
// oracle: default=tn
// #544: `0`, `""` and `null` are falsy: the writes under them never run.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    if (0) setN((x) => x + 1);
    if ("") setN((x) => x + 2);
    if (null) setN((x) => x + 3);
  }, [n]);
  return <div>{n}</div>;
}
