// oracle: react=loop
// #530: a class's `static {}` block runs where the class is defined.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  class C {
    static {
      setN(n + 1);
    }
  }
  return <div>{n}{C.name}</div>;
}
