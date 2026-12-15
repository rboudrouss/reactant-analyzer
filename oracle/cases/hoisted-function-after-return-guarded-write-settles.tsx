// oracle: react=converges
// oracle: default=tn
// #529: the hoisted helper's guard stops the loop.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    load();
  }, [n]);
  return <i>{n}</i>;
  function load() {
    if (n < 3) setN(n + 1);
  }
}
