// oracle: react=loop
// #553: a getter is called at each read, and makes a closure per call.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  const inc = () => setN((c) => c + 1);
  const nop = () => {};
  const on = (f: () => void) => ({ get run() { return () => { f(); }; } });
  const a = on(inc).run;
  const b = on(nop).run;
  useEffect(() => { a(); });
  return <i>{n}</i>;
}
