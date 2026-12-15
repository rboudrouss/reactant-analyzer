// oracle: react=converges
// oracle: default=tn
// #544: `5 === 6` is false and `5 < 5` too: the writes never run.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    if (5 === 6) setN((x) => x + 1);
    if (5 < 5) setN((x) => x + 1);
  }, [n]);
  return <div>{n}</div>;
}
