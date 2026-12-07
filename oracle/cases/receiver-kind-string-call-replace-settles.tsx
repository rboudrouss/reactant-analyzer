// oracle: react=converges
// oracle: default=tn
// #475: `String(x)` is a string (ECMA-262 §22.1.1.1), whose `replace` is
// the string's and navigates nowhere.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    const on = () => setN((k) => k + 1);
    window.addEventListener("navigate", on);
    return () => window.removeEventListener("navigate", on);
  }, []);
  useEffect(() => {
    document.title = String((window as any).__label).replace("-", " ");
  });
  return <div>{n}</div>;
}
