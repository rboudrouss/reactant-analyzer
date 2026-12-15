// oracle: react=loop
import { useEffect, useState } from "react";
let y = 1; class A { static m() { y = y + 1; } }
export function App() { const [n, setN] = useState(0);
  useEffect(() => { y = 1; A.m(); if (y === 2) setN((c) => c + 1); });
  return <i>{n}</i>; }
