// oracle: react=loop
// #531: `go` calls the closure `cb` holds when the child calls it, the one
// assigned after `go` was created.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  let cb = () => {};
  const go = () => cb();
  cb = () => setN((c) => c + 1);
  return <Child api={{ go }} n={n} />;
}
function Child({ api, n }: any) {
  useEffect(() => { api.go(); }, [n]);
  return <i>{n}</i>;
}
