// oracle: react=loop
// oracle: default=tp
// S72b: `a === 1` holds, the closure assigns `a = 2`, `a === 2` holds and
// the write runs after every render. Main kept this row only because the
// number narrowing keeps the value's other kinds, not by a proof.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let a: any = 1;
    const fa = () => {
      a = 2;
    };
    if (a === 1) {
      fa();
      if (a === 2) setN((c) => c + 1);
    }
  });
  return <i>{n}</i>;
}
