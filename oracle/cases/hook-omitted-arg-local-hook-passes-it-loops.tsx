// oracle: react=loop
// #296: a hook the component defines, which no inlining runs, passes the
// argument `useH()` omits.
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
  const useI = (o: boolean) => useH(o);
  return <i>{useI(true)}</i>;
}
