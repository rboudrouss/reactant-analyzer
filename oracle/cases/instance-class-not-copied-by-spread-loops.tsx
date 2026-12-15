// oracle: react=loop
import { useEffect, useState, useRef, useMemo } from "react";
export function App() { const [n, setN] = useState(0); 
  useEffect(() => { class A { static m() {} } const o: any = { constructor: { m() { setN((c) => c + 1); } }, ...new A() }; o.constructor.m(); });
  return <i>{n}</i>; }
