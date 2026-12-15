// oracle: react=converges
// oracle: default=tn
// #544: the twin: the subclass has no static member, so nothing `map` reaches writes `y`.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y: any = "a";
    class A extends Array {}
    new A().map((x) => x);
    if (y === "b") setN((c) => c + 1);
  });
  return <div>{n}</div>;
}
