// oracle: react=converges
// oracle: default=tn
// #475: a value that is a string or `undefined` is no DOM object: off
// `undefined` the call throws before it runs anything, off the string it is
// the string's `replace`.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    const on = () => setN((k) => k + 1);
    window.addEventListener("navigate", on);
    return () => window.removeEventListener("navigate", on);
  }, []);
  useEffect(() => {
    const v = n > 5 ? undefined : `#${n}`;
    document.title = (v as string).replace("#", "");
  });
  return <div>{n}</div>;
}
