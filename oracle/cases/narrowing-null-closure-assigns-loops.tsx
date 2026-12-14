// oracle: react=loop
// oracle: default=tp
// S72b: `b === null` holds, the closure assigns `b = 1`, `b !== null` holds
// and the write runs after every render.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let b: any = null;
    const fb = () => {
      b = 1;
    };
    if (b === null) {
      fb();
      if (b !== null) setN((c) => c + 1);
    }
  });
  return <i>{n}</i>;
}
