// oracle: react=converges
// #501: an indirect `eval` (through a name, a comma, `?.` or `window`) runs in
// the global scope: none of them assigns the local `y`.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y = 1;
    const ev = eval;
    ev("var y = 2");
    (0, eval)("var y = 3");
    eval?.("var y = 4");
    window.eval("var y = 5");
    if (y !== 1) setN((c) => c + 1);
  });
  return <i>{n}</i>;
}
