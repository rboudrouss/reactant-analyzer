// oracle: react=loop
// #553: one call site in `wrap`, run by two calls of it.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  const inc = () => setN((c) => c + 1);
  const nop = () => {};
  const on = (f: () => void) => () => { f(); };
  const wrap = (f: () => void) => on(f);
  const a = wrap(inc);
  const b = wrap(nop);
  useEffect(() => { a(); });
  return <i>{n}</i>;
}
