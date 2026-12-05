// oracle: react=loop
// #452. `o.forEach` is the object's own method, not the array builtin: it
// runs, and calls the setter in the render.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const o = {
    forEach(_cb: () => void) {
      setN((c) => c + 1);
    },
  };
  o.forEach(() => {});
  return <div>{n}</div>;
}
