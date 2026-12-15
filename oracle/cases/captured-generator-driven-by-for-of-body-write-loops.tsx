// oracle: react=loop
// #531: the `for…of` body sets `go` before the loop resumes the generator,
// whose code after the `yield` reads it.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y = 0;
    let go = false;
    function* f() { yield 1; if (go) y = 2; }
    for (const _ of f()) { go = true; }
    go = false;
    if (y === 2) setN((c) => c + 1);
  });
  return <div>{n}</div>;
}
