// oracle: react=loop
// #530: `new F()` of a function runs its body.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const F: any = function () {
    setN(n + 1);
  };
  const o = new F();
  return <div>{n}{typeof o}</div>;
}
