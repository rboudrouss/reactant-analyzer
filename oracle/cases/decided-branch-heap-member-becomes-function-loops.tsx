// oracle: react=loop
// oracle: default=tp
// #544: `h.f` is an object at the first test and a function at the second: the side the first rules out runs.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    const h: { f: {} } = { f: {} };
    while (true) {
      if (typeof h.f === "function") {
        setN((x) => x + 1);
        break;
      }
      h.f = () => 1;
    }
  }, [n]);
  return <div>{n}</div>;
}
