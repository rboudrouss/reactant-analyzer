// oracle: react=loop
// oracle: default=tp
// S72b: `typeof y === "string"` holds, then `f()` assigns a number, so
// `typeof y === "number"` holds and the write runs after every render. The
// value the analysis cannot place is a string at run time.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y: any = (window as any).__v ?? "a";
    const f = () => {
      y = 5;
    };
    if (typeof y === "string") {
      f();
      if (typeof y === "number") setN((c) => c + 1);
    }
  });
  return <i>{n}</i>;
}
