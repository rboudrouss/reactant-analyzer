// oracle: react=loop
import { useEffect, useState } from "react";

export function App() { const [n, setN] = useState(0);
  useEffect(() => { let y: any = 1; class B extends Array { constructor(k?: any) { super(); y = 2; } } class A extends Array { static [Symbol.species] = B; } new A().map((x) => x); if (y === 2) setN((c) => c + 1); });
  return <i>{n}</i>; }
