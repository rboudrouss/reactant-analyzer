// oracle: react=loop
// #530: `x instanceof C` calls `C[Symbol.hasInstance](x)`.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const C: any = {
    [Symbol.hasInstance](_: unknown) {
      setN(n + 1);
      return false;
    },
  };
  const is = ({} as unknown) instanceof C;
  return <div>{n}{String(is)}</div>;
}
