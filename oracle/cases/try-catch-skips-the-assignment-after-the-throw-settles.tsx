// oracle: react=converges
// #522: the throw comes before the write, so the handler reads `y` as before
// the `try`: the test is false and the effect settles.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y: number = 1;
    try {
      throw new Error("stop");
      y = 2;
    } catch {
      if (y === 2) setN((c) => c + 1);
    }
  });
  return <i>{n}</i>;
}
