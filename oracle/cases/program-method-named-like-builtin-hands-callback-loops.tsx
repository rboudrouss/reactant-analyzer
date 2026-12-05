// oracle: react=loop
// #452. The object's own `map` calls the callback it is passed with the
// setter: the callback writes in the render.
import { useState } from "react";

type S = (f: (c: number) => number) => void;

export function App() {
  const [n, setN] = useState(0);
  const o = {
    map(cb: (s: S) => void) {
      cb(setN);
      return 0;
    },
  };
  o.map((s) => s((c) => c + 1));
  return <div>{n}</div>;
}
