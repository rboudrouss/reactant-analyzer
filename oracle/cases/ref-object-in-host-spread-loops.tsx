// oracle: react=loop
// #551: React fills a ref it is handed by a spread on a host element.
import { useEffect, useRef, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  const inc = () => setN((c) => c + 1);
  const r = useRef<any>(null);
  const p = { ref: r };
  useEffect(() => { if (r.current) inc(); });
  return <i {...p}>{n}</i>;
}
