// oracle: react=loop
// #531: the disposal of an `await using` suspends, and the handler reads what was written meanwhile.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let go = 0;
    (async () => { try { await using x: any = { async [Symbol.asyncDispose]() {} }; throw 1; } catch { if (go === 2) setN((c: number) => c + 1); } })();
    go = 2;
  });
  return <i>{n}</i>;
}
