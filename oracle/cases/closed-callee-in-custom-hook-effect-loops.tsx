// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #358, the twin: the function the custom hook's effect calls calls the
// setter it is handed, on every run of an effect that depends on the state.
import { useEffect, useState } from "react";

function bump(set: (f: (c: number) => number) => void) {
  set((c) => c + 1);
  return 1;
}

function useX() {
  const [n, setN] = useState(0);
  useEffect(() => {
    bump(setN);
  }, [n]);
  return n;
}

export function App() {
  const n = useX();
  return <div>{n}</div>;
}
