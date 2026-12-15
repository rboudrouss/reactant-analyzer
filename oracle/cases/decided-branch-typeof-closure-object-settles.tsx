// oracle: react=converges
// oracle: default=tn
// #544: a closure is a `"function"`, never an `"object"`.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const cb = () => 1;
  useEffect(() => {
    if (typeof cb === "object") setN((x) => x + 1);
  }, [n]);
  return <div>{n}</div>;
}
