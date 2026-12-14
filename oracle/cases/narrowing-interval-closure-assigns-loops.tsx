// oracle: react=loop
// oracle: default=tp
// S72b: `d < 2` holds, the closure assigns `d = 2`, `d >= 2` holds and the
// write runs after every render.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let d: any = 1;
    const fd = () => {
      d = 2;
    };
    if (d < 2) {
      fd();
      if (d >= 2) setN((k) => k + 1);
    }
  });
  return <i>{n}</i>;
}
