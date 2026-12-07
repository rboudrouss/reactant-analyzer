// oracle: react=converges
// oracle: default=tn
// #475: under a strict `v === "a-b"` the value is that string.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    const on = () => setN((k) => k + 1);
    window.addEventListener("navigate", on);
    return () => window.removeEventListener("navigate", on);
  }, []);
  useEffect(() => {
    const v: any = (window as any).__label;
    if (v === "a-b") document.title = v.replace("-", " ");
  });
  return <div>{n}</div>;
}
