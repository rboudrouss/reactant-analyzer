// oracle: react=converges
// oracle: default=tn
// #529: the first of two declarations of one name is bound nowhere.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    f();
  }, [n]);
  return <i>{n}</i>;
  function f() {
    setN(n + 1);
  }
  function f() {}
}
