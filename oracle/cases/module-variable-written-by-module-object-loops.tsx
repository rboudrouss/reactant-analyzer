// oracle: react=loop
import { useEffect, useState } from "react";
let y = 1; const A = { m() { y = y + 1; } }; function go(K: any) { K.m(); }
export function App() { const [n, setN] = useState(0);
  useEffect(() => { y = 1; go(A); if (y === 2) setN((c) => c + 1); });
  return <i>{n}</i>; }
