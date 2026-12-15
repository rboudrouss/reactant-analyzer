// oracle: react=loop
import { useEffect, useState } from "react";

export function App() { const [n, setN] = useState(0);
  useEffect(() => { let y: any = 1; class A extends Array {  } class C extends A { static get [Symbol.species]() { y = 2; return Array; } } new C().map((x) => x); if (y === 2) setN((c) => c + 1); });
  return <i>{n}</i>; }
