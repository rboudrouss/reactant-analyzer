// oracle: react=loop
// oracle: default=tp
// #522: the handler reads `y` as the body left it when it threw, not as before
// the `try`.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y: number = 1;
    try {
      y = 2;
      throw new Error("stop");
    } catch {
      if (y === 2) setN((c) => c + 1);
    }
  });
  return <i>{n}</i>;
}
