// oracle: react=loop
// #531: the test before the `yield` proves nothing after it: the consumer set
// `go` before resuming the generator.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let go = false;
    function* f() { if (go) return; yield 1; if (go) setN((c) => c + 1); }
    const i = f();
    i.next();
    go = true;
    i.next();
  });
  return <div>{n}</div>;
}
