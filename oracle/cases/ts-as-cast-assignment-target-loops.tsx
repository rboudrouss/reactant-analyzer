// oracle: react=loop
// oracle: default=tp
// #520: `(y as any) = 2` writes `y`.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y: number = 1;
    (y as any) = 2;
    if (y === 2) setN((c) => c + 1);
  });
  return <i>{n}</i>;
}
