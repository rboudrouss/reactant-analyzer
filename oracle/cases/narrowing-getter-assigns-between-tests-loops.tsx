// oracle: react=loop
// oracle: default=tp
// S72b: a getter of the program runs at the read `o.v` and assigns `y`
// between the two tests, so both hold and the write runs after every render.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y: any = (window as any).__v ?? "a";
    const o = {
      get v() {
        y = "b";
        return 1;
      },
    };
    if (y === "a") {
      void o.v;
      if (y === "b") setN((c) => c + 1);
    }
  });
  return <i>{n}</i>;
}
