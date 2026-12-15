// oracle: react=loop
// #553: one reducer run per dispatch, whose closures the state keeps.
import { useEffect, useReducer, useState } from "react";
type Runs = Record<string, () => void>;
export function App() {
  const [n, setN] = useState(0);
  const inc = () => setN((c) => c + 1);
  const nop = () => {};
  const [s, add] = useReducer((s: Runs, a: { k: string; f: () => void }) => ({ ...s, [a.k]: () => a.f() }), {} as Runs);
  useEffect(() => { add({ k: "a", f: inc }); add({ k: "b", f: nop }); }, []);
  useEffect(() => { s.a?.(); });
  return <i>{n}</i>;
}
