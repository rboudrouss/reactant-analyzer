// oracle: react=loop
// #531: a closure holds the variable. The `.then` callback runs after
// `go = true`, which the effect makes after creating it.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let go = false;
    Promise.resolve().then(() => { if (go) setN((c) => c + 1); });
    go = true;
  });
  return <div>{n}</div>;
}
