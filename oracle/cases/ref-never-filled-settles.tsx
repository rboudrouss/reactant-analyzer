// oracle: react=converges
// #551: nothing writes the ref, whose test is false at every render.
import { useEffect, useRef, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  const inc = () => setN((c) => c + 1);
  const r = useRef<any>(null);
  useEffect(() => { if (r.current) inc(); });
  return <i>{n}</i>;
}
