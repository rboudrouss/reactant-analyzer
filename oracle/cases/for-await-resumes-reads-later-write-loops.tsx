// oracle: react=loop
// #531: a `for await…of` suspends at each step, and the body reads what was written meanwhile.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let go = 0;
    (async () => { for await (const _ of [1]) { if (go === 2) setN((c: number) => c + 1); } })();
    go = 2;
  });
  return <i>{n}</i>;
}
