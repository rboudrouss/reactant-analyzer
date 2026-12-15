// oracle: react=loop
// #531: `cb` reads `mk`'s own `x`, declared after it, not the component's.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  const mk = () => { const cb = () => x(); const x = () => setN(n + 1); return cb; };
  const x = () => {};
  const cb = mk();
  useEffect(() => { cb(); });
  return <i>{n}</i>;
}
