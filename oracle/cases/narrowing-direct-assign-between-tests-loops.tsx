// oracle: react=loop
// oracle: default=tp
// S72b: the body itself assigns `y` between its two tests, so both hold and
// the write runs after every render.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y: any = (window as any).__v ?? "a";
    if (y === "a") {
      y = "b";
      if (y === "b") setN((c) => c + 1);
    }
  });
  return <i>{n}</i>;
}
