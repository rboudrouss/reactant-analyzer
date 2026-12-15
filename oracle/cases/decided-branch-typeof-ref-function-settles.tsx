// oracle: react=converges
// oracle: default=tn
// #544: a `useRef` object is no function.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const r = useRef<any>(null);
  useEffect(() => {
    if (typeof r === "function") (r as any)(() => setN((x) => x + 1));
  }, [n]);
  return <div>{n}</div>;
}
