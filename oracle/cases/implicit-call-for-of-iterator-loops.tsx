// oracle: react=loop
// #530: a `for…of` calls its operand's `Symbol.iterator`, with the setter, at
// every render.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const it = {
    [Symbol.iterator]() {
      setN(n + 1);
      return [][Symbol.iterator]();
    },
  };
  for (const _ of it) {
    void _;
  }
  return <div>{n}</div>;
}
