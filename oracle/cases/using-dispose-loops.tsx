// oracle: react=loop
// #530: a `using` declaration calls its value's `Symbol.dispose` at the end
// of the block.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  {
    using d = {
      [Symbol.dispose]() {
        setN(n + 1);
      },
    };
    void d;
  }
  return <div>{n}</div>;
}
