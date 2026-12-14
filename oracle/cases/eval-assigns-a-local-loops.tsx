// oracle: react=loop
// oracle: default=tp
// #501: a direct `eval` may assign any binding of its scope: `y` is 2 after it.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y: number | null = null;
    eval("y = 2");
    if (y !== null) setN((c) => c + 1);
  });
  return <i>{n}</i>;
}
