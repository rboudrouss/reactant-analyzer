// oracle: react=loop
// #551: a child fills the ref its parent calls.
import { useEffect, useRef, useState } from "react";
function K({ x, f }: any) { useEffect(() => { x.current = f; }, []); return null; }
export function App() {
  const [n, setN] = useState(0);
  const inc = () => setN((c) => c + 1);
  const r = useRef<any>(null);
  useEffect(() => { r.current?.(); });
  return <><K x={r} f={inc} />{n}</>;
}
