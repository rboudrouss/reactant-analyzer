// oracle: react=converges
// oracle: default=tn
// #544: a write under `if (false)` never runs: no loop row.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    if (false) setN((x) => x + 1);
  });
  return <div>{n}</div>;
}
