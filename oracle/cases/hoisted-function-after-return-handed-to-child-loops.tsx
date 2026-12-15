// oracle: react=loop
// oracle: default=tp
// #529: the helpers after the `return` reach the child as a prop, one calling
// the other.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  return <Child api={{ go }} n={n} />;
  function go() {
    bump();
  }
  function bump() {
    setN(n + 1);
  }
}

function Child({ api, n }: any) {
  useEffect(() => {
    api.go();
  }, [n]);
  return <i>{n}</i>;
}
