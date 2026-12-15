// oracle: react=converges
// #551: only a click fills the ref.
import { useEffect, useRef, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  const inc = () => setN((c) => c + 1);
  const r = useRef<any>(null);
  useEffect(() => { r.current?.look(); });
  return <i onClick={() => { r.current = { look: inc }; }}>{n}</i>;
}
