// oracle: react=loop
// #531: the part of an async function after its `await` runs after the
// caller's `go = true`.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let go = false;
    const f = async () => { await 0; if (go) setN((c) => c + 1); };
    f();
    go = true;
  });
  return <div>{n}</div>;
}
