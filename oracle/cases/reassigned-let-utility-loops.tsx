// oracle: react=loop
// #464: `bump` is assigned a function that bumps the state before the effect
// calls it; the no-op it is initialised with never runs.
import { useEffect, useState } from "react";

let bump = (set: (f: (c: number) => number) => void) => {};
bump = (set) => set((c) => c + 1);

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    bump(setN);
  }, [n]);
  return <div>{n}</div>;
}
