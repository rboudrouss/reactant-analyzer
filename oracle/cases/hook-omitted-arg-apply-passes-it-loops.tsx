// oracle: react=loop
// #296: `useH.apply` passes the argument `useH()` omits.
import { useEffect, useState } from "react";

function useH(opt?: boolean) {
  const [n, setN] = useState(0);
  useEffect(() => {
    if (opt) setN((c) => c + 1);
  });
  return n;
}

export function App() {
  useH();
  return <i>{useH.apply(null, [true])}</i>;
}
