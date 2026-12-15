// oracle: react=loop
// oracle: default=tp
// #544: the twin: the name holds an object at its creation and a function when the closure reads it.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let x: any = {};
    const g = () => {
      if (typeof x === "function") setN((v) => v + 1);
    };
    x = () => 1;
    g();
  }, [n]);
  return <div>{n}</div>;
}
