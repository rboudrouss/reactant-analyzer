// oracle: react=loop
// #530: `[...it]` iterates `it`, which calls its `Symbol.iterator`.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const it = {
    [Symbol.iterator]() {
      setN(n + 1);
      return [][Symbol.iterator]();
    },
  };
  const all = [...it];
  return <div>{n}{all.length}</div>;
}
