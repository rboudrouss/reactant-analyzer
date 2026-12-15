// oracle: react=converges
// oracle: default=tn
// #544: two different strings are never `===`.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    if (("a" as string) === "b") setN((x) => x + 1);
  }, [n]);
  return <div>{n}</div>;
}
