// oracle: react=loop
// oracle: default=tp
// #544: the twin: `5 === 5` and `5 <= 5` hold.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    if (5 === 5 && 5 <= 5) setN((x) => x + 1);
  }, [n]);
  return <div>{n}</div>;
}
