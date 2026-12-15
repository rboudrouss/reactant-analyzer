// oracle: react=loop
// oracle: default=tp
// #529: `go` names `load` before the bindings `load` reads are made.
import { useEffect, useState } from "react";

export function App() {
  const go = () => load();
  const [n, setN] = useState(0);
  const step = 1;
  function load() {
    setN(n + step);
  }
  return <Child api={{ load, go }} n={n} />;
}

function Child({ api, n }: any) {
  useEffect(() => {
    api.load();
  }, [n]);
  return <i>{n}</i>;
}
