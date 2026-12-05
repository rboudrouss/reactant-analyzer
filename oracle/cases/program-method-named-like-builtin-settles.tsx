// oracle: react=converges
// #452's neighbour. The object's own `forEach` calls its callback, which
// writes nothing: the render settles.
import { useState } from "react";

export function App() {
  const [n] = useState(0);
  const o = {
    forEach(cb: (x: number) => void) {
      cb(1);
    },
  };
  let total = 0;
  o.forEach((x) => {
    total += x;
  });
  return <div>{n + total}</div>;
}
