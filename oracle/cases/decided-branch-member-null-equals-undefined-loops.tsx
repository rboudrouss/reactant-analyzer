// oracle: react=loop
// oracle: default=tp
// #544: the twin: `null == undefined` holds.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    const o: { f: undefined | {} } = { f: undefined };
    if (o.f == null) setN((x) => x + 1);
  }, [n]);
  return <div>{n}</div>;
}
