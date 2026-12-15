// oracle: react=loop
// #553: `on` makes one closure per call; the one `a` holds still runs
// `inc` after the second call.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  const inc = () => setN((c) => c + 1);
  const nop = () => {};
  const on = (f: () => void) => () => { f(); };
  const a = on(inc);
  const b = on(nop);
  useEffect(() => { a(); });
  return <i>{n}</i>;
}
