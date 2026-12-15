// oracle: react=loop
// #553: the second call runs between the first one and the run of what it
// made.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  const inc = () => setN((c) => c + 1);
  const nop = () => {};
  const on = (f: () => void) => () => () => { f(); };
  const a = on(inc);
  const b = on(nop);
  useEffect(() => { const x = a(); const y = b(); x(); });
  return <i>{n}</i>;
}
