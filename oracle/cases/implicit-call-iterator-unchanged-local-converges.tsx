// oracle: react=converges
// #530, the precision side: the iterator a `for…of` runs writes the tested
// local the value it holds, so the effect never sets the state.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y = 1;
    const it = {
      [Symbol.iterator]() {
        y = 1;
        return [][Symbol.iterator]();
      },
    };
    for (const _ of it) {
      void _;
    }
    if (y === 2) setN((c) => c + 1);
  });
  return <div>{n}</div>;
}
