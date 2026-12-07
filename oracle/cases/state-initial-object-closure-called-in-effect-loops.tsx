// oracle: react=loop
// #471: the slot hands its initial value back in the effect too, which runs
// after every render and calls the closure it holds.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const [s] = useState({ tick: () => setN(Math.random()) });
  useEffect(() => {
    s.tick();
  });
  return <p>{n}</p>;
}
