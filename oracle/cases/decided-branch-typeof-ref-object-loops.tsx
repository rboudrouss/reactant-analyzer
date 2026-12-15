// oracle: react=loop
// oracle: default=tp
// #544: the twin: a `useRef` object is an `"object"`.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const r = useRef<any>(null);
  useEffect(() => {
    if (typeof r === "object") setN((x) => x + 1);
  }, [n]);
  return <div>{n}</div>;
}
