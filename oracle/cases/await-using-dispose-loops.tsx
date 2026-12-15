// oracle: react=loop
// #530: an `await using` calls `Symbol.asyncDispose` at the end of the block.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    (async () => {
    let y = 0;
    { await using x: any = { async [Symbol.asyncDispose]() { y = 2; } }; y = 1; }
    if (y === 2) setN(c => c + 1);
    })();
  });
  return <div>{n}</div>;
}
