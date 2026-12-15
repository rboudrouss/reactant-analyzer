// oracle: react=loop
// oracle: default=tp
// #544: the twin: `n + 1 > 0` holds at every value the write leaves.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    if (n + 1 > 0) setN((x) => x + 1);
  }, [n]);
  return <div>{n}</div>;
}
