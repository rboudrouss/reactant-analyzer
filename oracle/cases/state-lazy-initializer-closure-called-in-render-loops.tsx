// oracle: react=loop
// #471: the slot holds what the lazy initializer returns, a closure the
// render calls through it.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const [tick] = useState(() => () => setN(Math.random()));
  tick();
  return <p>{n}</p>;
}
