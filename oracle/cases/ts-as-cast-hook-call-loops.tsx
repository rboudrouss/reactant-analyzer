// oracle: react=loop
// oracle: default=tp
// #520: a hook called through `as any` is a hook call: its effect loops.
import { useEffect, useState } from "react";

function useTick() {
  const [n, setN] = useState(0);
  useEffect(() => {
    setN((c) => c + 1);
  });
  return n;
}

export function App() {
  return <i>{(useTick as any)()}</i>;
}
