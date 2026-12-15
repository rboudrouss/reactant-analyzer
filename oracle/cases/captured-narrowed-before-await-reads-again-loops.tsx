// oracle: react=loop
// #531: the test before the `await` proves nothing after it: the caller set
// `go` in between.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let go = false;
    const f = async () => { if (go) return; await 0; if (go) setN((c) => c + 1); };
    f();
    go = true;
  });
  return <div>{n}</div>;
}
