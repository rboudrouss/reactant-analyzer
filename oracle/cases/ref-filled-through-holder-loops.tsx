// oracle: react=loop
// #551: the ref is written through an object that holds it.
import { useEffect, useMemo, useRef, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  const inc = () => setN((c) => c + 1);
  const r = useRef<any>(null);
  const h = useMemo(() => ({ r }), []);
  useEffect(() => { h.r.current = inc; }, []);
  useEffect(() => { r.current?.(); });
  return <i>{n}</i>;
}
