// oracle: react=converges
// oracle: default=tn
// oracle: warnUnfollowedHandOvers=tn
// #358: a function of the program a custom hook's effect calls is a body the
// analysis runs; it neither calls nor keeps the setter it is handed.
import { useEffect, useState } from "react";

function keep(set: (f: (c: number) => number) => void) {
  return set ? 1 : 0;
}

function useX() {
  const [n, setN] = useState(0);
  useEffect(() => {
    keep(setN);
  }, [n]);
  return n;
}

export function App() {
  const n = useX();
  return <div>{n}</div>;
}
