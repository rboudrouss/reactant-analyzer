// oracle: react=loop
import { useEffect, useState } from "react";
let y = 1; class A { m() { y = y + 1; } } const a = new A();
export function App() { const [n, setN] = useState(0);
  useEffect(() => { y = 1; a.m(); if (y === 2) setN((c) => c + 1); });
  return <i>{n}</i>; }
