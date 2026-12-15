// oracle: react=loop
// #296: a bound `useH` passes the argument `useH()` omits.
import { useEffect, useState } from "react";

function useH(opt?: boolean) {
  const [n, setN] = useState(0);
  useEffect(() => {
    if (opt) setN((c) => c + 1);
  });
  return n;
}

const useBound = useH.bind(null, true);

export function App() {
  useH();
  return <i>{useBound()}</i>;
}
