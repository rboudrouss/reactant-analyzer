// oracle: react=loop
// #551: a child copies its element into the parent's ref.
import { useEffect, useRef, useState } from "react";
function K({ x }: any) { return <b ref={(e) => { x.current = e; }} />; }
export function App() {
  const [n, setN] = useState(0);
  const inc = () => setN((c) => c + 1);
  const r = useRef<any>(null);
  useEffect(() => { if (r.current) inc(); });
  return <><K x={r} />{n}</>;
}
