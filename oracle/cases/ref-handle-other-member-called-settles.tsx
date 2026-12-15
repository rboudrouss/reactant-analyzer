// oracle: react=converges
// #551: the ref holds what the program wrote there, so a call of one member
// runs no other.
import { useEffect, useRef, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  const r = useRef<any>(null);
  useEffect(() => { r.current = { go() { setN((c) => c + 1); }, look() {} }; }, []);
  useEffect(() => { r.current.look(); });
  return <i onClick={() => r.current.go()}>{n}</i>;
}
