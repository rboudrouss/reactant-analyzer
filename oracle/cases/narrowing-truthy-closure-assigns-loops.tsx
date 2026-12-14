// oracle: react=loop
// oracle: default=tp
// S72b: `!c` holds, the closure assigns an object, `c` is truthy and the
// write runs after every render.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let c: any = undefined;
    const fc = () => {
      c = {};
    };
    if (!c) {
      fc();
      if (c) setN((k) => k + 1);
    }
  });
  return <i>{n}</i>;
}
