// oracle: react=loop
// oracle: default=tp
// `load` is created before `setN` is bound, and the child runs it: a closure
// captures variables, so it holds what they are bound to when it leaves.
import { useEffect, useState } from "react";

export function App() {
  const load = () => {
    setN(n + 1);
  };
  const [n, setN] = useState(0);
  return <Child api={{ load }} n={n} />;
}

function Child({ api, n }: any) {
  useEffect(() => {
    api.load();
  }, [n]);
  return <i>{n}</i>;
}
