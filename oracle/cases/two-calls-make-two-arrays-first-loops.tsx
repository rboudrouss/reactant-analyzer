// oracle: react=loop
// #553: an array literal two calls evaluate is two arrays.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  const inc = () => setN((c) => c + 1);
  const nop = () => {};
  const on = (f: () => void) => [f];
  const a = on(inc);
  const b = on(nop);
  useEffect(() => { a[0](); });
  return <i>{n}</i>;
}
