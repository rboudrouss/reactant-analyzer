// oracle: react=loop
// oracle: default=tp
// S72b: `run` tests `y`, awaits, and tests it again. While it is suspended
// the effect goes on and assigns `y`, so the second test holds when it
// resumes and the write runs after every render. A name the suspended body
// does not declare holds what any body may store there after the `await`.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y: any = 1;
    const run = async () => {
      if (y === 1) {
        await Promise.resolve();
        if (y === 2) setN((c) => c + 1);
      }
    };
    run();
    y = 2;
  });
  return <i>{n}</i>;
}
