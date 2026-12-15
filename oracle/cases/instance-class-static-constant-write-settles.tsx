// oracle: react=converges
import { useEffect, useState, useRef, useMemo } from "react";

export function App() { const [n, setN] = useState(0); 
  useEffect(() => { class A { static m() { setN(3); } } const a = new A(); (a.constructor as any).m(); });
  return <i>{n}</i>; }
