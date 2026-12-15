// oracle: react=loop
// oracle: default=tp
// #544: `o.f` is an object when the loop is entered, `null` after its first turn: the code after it runs.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    const o: { f: {} | null } = { f: {} };
    while (o.f) o.f = null;
    setN((x) => x + 1);
  }, [n]);
  return <div>{n}</div>;
}
