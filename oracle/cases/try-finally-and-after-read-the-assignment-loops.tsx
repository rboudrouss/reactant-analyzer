// oracle: react=loop
// oracle: default=tp
// #522: an empty handler, then `finally` and the code after the `try` read `y`
// as the body left it when it threw.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y = false;
    let z = false;
    try {
      y = true;
      throw new Error("stop");
    } catch {
    } finally {
      if (y) z = true;
    }
    if (z) setN((c) => c + 1);
  });
  return <i>{n}</i>;
}
