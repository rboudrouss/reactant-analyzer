// oracle: react=converges
// oracle: default=tn
// #544: `o.f == null` is false on an object.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    const o = { f: {} };
    if (o.f == null) setN((x) => x + 1);
  }, [n]);
  return <div>{n}</div>;
}
