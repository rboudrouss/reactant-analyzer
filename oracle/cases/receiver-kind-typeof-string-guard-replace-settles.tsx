// oracle: react=converges
// oracle: default=tn
// #475: under `typeof v === "string"` the value is a string, whose `replace`
// navigates nowhere, whatever `v` may be elsewhere.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    const on = () => setN((k) => k + 1);
    window.addEventListener("navigate", on);
    return () => window.removeEventListener("navigate", on);
  }, []);
  useEffect(() => {
    const v: unknown = (window as any).__label;
    if (typeof v === "string") document.title = v.replace("-", " ");
  });
  return <div>{n}</div>;
}
