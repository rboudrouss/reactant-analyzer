// oracle: react=loop
// oracle: default=tp
// `go` is created before the `bump` it calls, and reaches `Child` through
// `Mid` inside an object.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const go = () => bump();
  const bump = () => setN((c) => c + 1);
  return <Mid api={{ go }} n={n} />;
}

function Mid({ api, n }: any) {
  return <Child onGo={api.go} n={n} />;
}

function Child({ onGo, n }: any) {
  useEffect(() => {
    onGo();
  }, [n]);
  return <i>{n}</i>;
}
