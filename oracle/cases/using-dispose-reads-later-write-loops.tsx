// oracle: react=loop
// #530: the disposal of a `using` runs where control leaves the block, and
// reads what the block wrote after the declaration.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y = 0; let go = false;
    { using x: any = { [Symbol.dispose]() { if (go) y = 2; } }; go = true; }
    if (y === 2) setN(c => c + 1);
  });
  return <div>{n}</div>;
}
