// oracle: react=loop
// oracle: default=tp
// #520: `(useTick<number>)()` calls `useTick`: the type arguments mean nothing at
// run time.
import { useEffect, useState } from "react";

function useTick<T = number>(_seed?: T) {
  const [n, setN] = useState(0);
  useEffect(() => {
    setN((c) => c + 1);
  });
  return n;
}

export function App() {
  return <i>{(useTick<number>)()}</i>;
}
