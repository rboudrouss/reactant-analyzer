// oracle: react=loop
// oracle: default=tp
// #544: the twin of `if (false)`: under `if (true)` the write runs at every commit.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    if (true) setN((x) => x + 1);
  });
  return <div>{n}</div>;
}
