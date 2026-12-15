// oracle: react=loop
// oracle: default=tp
// #544: the twin: `"0"` is a non-empty string, truthy.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    if ("0") setN((x) => x + 1);
  }, [n]);
  return <div>{n}</div>;
}
