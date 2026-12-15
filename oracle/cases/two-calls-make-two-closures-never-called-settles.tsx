// oracle: react=converges
// #553's neighbour: nothing calls what either call made.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  const inc = () => setN((c) => c + 1);
  const nop = () => {};
  const on = (f: () => void) => () => { f(); };
  const a = on(inc);
  const b = on(nop);
  useEffect(() => { document.title = typeof a + typeof b; });
  return <i>{n}</i>;
}
