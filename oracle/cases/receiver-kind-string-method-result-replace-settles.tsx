// oracle: react=converges
// oracle: default=tn
// #475: a string method of a string returns a string (ECMA-262 §22.1.3.30
// `String.prototype.toLowerCase`), whose `replace` is the string's: no
// navigation, so the `navigate` listener never runs and the effect's run
// writes nothing.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    const on = () => setN((k) => k + 1);
    window.addEventListener("navigate", on);
    return () => window.removeEventListener("navigate", on);
  }, []);
  useEffect(() => {
    const slug = `#Tab-${n}`.toLowerCase().replace("#", "");
    document.title = slug;
  });
  return <div>{n}</div>;
}
