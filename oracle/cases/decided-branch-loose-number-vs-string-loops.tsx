// oracle: react=loop
// oracle: default=tp
// #544: the twin: `==` converts, `5 == "5"` holds; the analysis decides no `==` across kinds.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const k = 5;
  useEffect(() => {
    if ((k as any) == "5") setN((x) => x + 1);
  }, [n]);
  return <div>{n}</div>;
}
