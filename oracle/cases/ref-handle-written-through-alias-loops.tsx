// oracle: react=loop
// #551: the handle the ref holds is written by another name.
import { useEffect, useRef, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  const inc = () => setN((c) => c + 1);
  const nop = () => {};
  const r = useRef<any>(null);
  useEffect(() => { const h: any = { look: nop }; r.current = h; h.look = inc; }, []);
  useEffect(() => { r.current.look(); });
  return <i>{n}</i>;
}
