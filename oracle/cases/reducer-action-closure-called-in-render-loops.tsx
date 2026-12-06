// oracle: react=loop
// #471: a dispatch stores what the reducer returns, here the action the
// effect built, whose closure the next render calls.
import { useEffect, useReducer, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const [s, dispatch] = useReducer((_: any, a: any) => a, { tick() {} });
  useEffect(() => {
    dispatch({ tick: () => setN(Math.random()) });
  }, []);
  s.tick();
  return <p>{n}</p>;
}
