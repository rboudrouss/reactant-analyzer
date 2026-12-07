// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #28: no provider at all; the default value holds a closure that calls the
// setter a component stored in a module binding. The consumer calls it after
// every render: each call steps the state.
import { createContext, useContext, useEffect, useState } from "react";

let setGlobal: (f: (n: number) => number) => void = () => {};
const Ctx = createContext({ bump: () => setGlobal((n) => n + 1) });

export function App() {
  const [n, setN] = useState(0);
  setGlobal = setN;
  const c = useContext(Ctx);
  useEffect(() => {
    c.bump();
  });
  return <p>{n}</p>;
}
