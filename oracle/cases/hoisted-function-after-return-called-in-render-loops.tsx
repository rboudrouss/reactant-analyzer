// oracle: react=loop
// oracle: default=tp
// #529: a declaration after the `return` is bound from the start of the body.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  bump();
  return <i>{n}</i>;
  function bump() {
    setN(n + 1);
  }
}
