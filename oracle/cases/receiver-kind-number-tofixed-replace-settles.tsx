// oracle: react=converges
// oracle: default=tn
// #475: `toFixed` of a number is a string (ECMA-262 §21.1.3.3), whose
// `replace` navigates nowhere.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    const on = () => setN((k) => k + 1);
    window.addEventListener("navigate", on);
    return () => window.removeEventListener("navigate", on);
  }, []);
  useEffect(() => {
    document.title = (n * 1.5).toFixed(1).replace(".", ",");
  });
  return <div>{n}</div>;
}
