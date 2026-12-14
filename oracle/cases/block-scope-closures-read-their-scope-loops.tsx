// oracle: react=loop
// oracle: default=tp
// #521: `before`, made before the block, reads the outer `y` even when called
// in it; `after`, made in the block, reads the block's `y` once it is over.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y: any = 1;
    const before = () => y;
    let after: any;
    {
      let y = 5;
      after = () => y;
      if (before() === 1) void 0;
    }
    if (after() === 5 && before() === 1) setN((k) => k + 1);
  });
  return <i>{n}</i>;
}
