// oracle: react=loop
// oracle: default=tp
// #529: of two declarations of one name, the last is bound, from the start.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  function f() {
    return 0;
  }
  useEffect(() => {
    f();
  }, [n]);
  return <i>{n}</i>;
  function f() {
    setN(n + 1);
    return 1;
  }
}
