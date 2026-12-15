// oracle: react=loop
// #530: `new (make())()` runs the body of the function `make` returns.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const make = (): any =>
    function () {
      setN(n + 1);
    };
  const o = new (make())();
  return <div>{n}{typeof o}</div>;
}
