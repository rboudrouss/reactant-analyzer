// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #501: a direct `eval` in the render may call the setter: it is handed over
// there.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  eval("setN(n + 1)");
  return <i>{n}</i>;
}
