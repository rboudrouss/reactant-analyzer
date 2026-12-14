// oracle: react=loop
// oracle: default=tp
// #523: `y++` is the value `y` held before the update, 0 here.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y = 0;
    const z = y++;
    if (z === 0) setN((c) => c + 1);
  });
  return <i>{n}</i>;
}
