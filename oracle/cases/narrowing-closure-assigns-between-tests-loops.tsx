// oracle: react=loop
// oracle: default=tp
// S72b: `y === "a"` holds, then `f()` assigns `y = "b"`, so `y === "b"` holds
// too and the write counts the state up after every render. What the first
// test proved of `y` does not hold past the call: no guard's fact on a name
// some body assigns passes to the next guard.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    const on = () => setN((c) => c + 1);
    window.addEventListener("popstate", on);
    return () => window.removeEventListener("popstate", on);
  }, []);
  useEffect(() => {
    let y: any = "a";
    const f = () => {
      y = "b";
    };
    if (y === "a") {
      f();
      if (y === "b") setN((c) => c + 1);
    }
  });
  return <i>{n}</i>;
}
