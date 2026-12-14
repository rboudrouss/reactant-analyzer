// oracle: react=loop
// oracle: default=tp
// #529: a declaration after the `return` is bound from the start of the body.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    load();
  }, [n]);
  return <i>{n}</i>;
  function load() {
    setN(n + 1);
  }
}
