// oracle: react=converges
// oracle: default=tn
// S72b, the precision the narrowing keeps: nothing assigns `y` between its
// two tests, so `y === "a"` and `y === "b"` never hold together and the
// write never runs.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    const y: any = (window as any).__v ?? "a";
    if (y === "a") {
      if (y === "b") setN((c) => c + 1);
    }
  });
  return <i>{n}</i>;
}
