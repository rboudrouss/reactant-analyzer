// oracle: react=loop
// #530: `super()` constructs what `extends make()` evaluated to.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const make = () =>
    class {
      constructor() {
        setN(n + 1);
      }
    };
  class C extends make() {}
  const c = new C();
  return <div>{n}{typeof c}</div>;
}
