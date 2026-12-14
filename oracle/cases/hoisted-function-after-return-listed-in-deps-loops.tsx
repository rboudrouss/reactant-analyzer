// oracle: react=loop
// oracle: default=tp
// #529: `load` is a new function at every render, so the effect re-runs.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    setN((c) => c + 1);
  }, [load]);
  return <i>{n}</i>;
  function load() {
    return n;
  }
}
