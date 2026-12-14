// oracle: react=loop
// oracle: default=tp
// #521: a block's destructuring declares its own `n`; the state `n` the test
// reads after the block is never `null`.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    {
      const { n } = { n: null };
      void n;
    }
    if (n !== null) setN((k) => k + 1);
  });
  return <i>{n}</i>;
}
