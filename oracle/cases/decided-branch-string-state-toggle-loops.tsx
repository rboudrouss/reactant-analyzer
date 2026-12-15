// oracle: react=loop
// oracle: default=tp
// #544: the twin: a string state compared with a constant is not decided, the write flips it each run.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [s, setS] = useState("a");
  useEffect(() => {
    if (s === "b") setS("a");
    else setS("b");
  }, [s]);
  return <div>{s}</div>;
}
