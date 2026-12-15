// oracle: react=loop
// #531: a generator's body runs when its consumer first drives it, after
// `go = true`.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let go = false;
    function* f() { if (go) setN((c) => c + 1); yield 1; }
    const i = f();
    go = true;
    i.next();
  });
  return <div>{n}</div>;
}
