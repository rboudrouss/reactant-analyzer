// oracle: react=converges
// oracle: default=tn
// #544: `===` converts nothing: a number never equals a string.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const k = 5;
  useEffect(() => {
    if ((k as any) === "5") setN((x) => x + 1);
  }, [n]);
  return <div>{n}</div>;
}
