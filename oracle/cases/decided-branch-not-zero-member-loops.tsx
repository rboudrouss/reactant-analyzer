// oracle: react=loop
// oracle: default=tp
// #544: the twin: `!o.f` is true on `0`.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    const o = { f: 0 };
    if (!o.f) setN((x) => x + 1);
  }, [n]);
  return <div>{n}</div>;
}
