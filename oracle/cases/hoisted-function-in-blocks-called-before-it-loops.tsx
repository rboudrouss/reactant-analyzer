// oracle: react=loop
// oracle: default=tp
// #529: a declaration in a block (an `if` arm, a loop body, a `try`, a labelled
// block) is bound from the start of that block.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    try {
      for (let i = 0; i < 1; i++) {
        if (n >= 0) {
          l: {
            load();
            break l;
            function load() {
              setN(n + 1);
            }
          }
        }
      }
    } catch {}
  }, [n]);
  return <i>{n}</i>;
}
