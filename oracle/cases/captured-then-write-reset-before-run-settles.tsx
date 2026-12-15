// oracle: react=converges
// #531's neighbour: `go` is set and reset before the callback runs, and the
// callback is created after the reset, so it reads `false`.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let go = true;
    go = false;
    const read = go;
    Promise.resolve().then(() => { if (read) setN((c) => c + 1); });
  });
  return <div>{n}</div>;
}
