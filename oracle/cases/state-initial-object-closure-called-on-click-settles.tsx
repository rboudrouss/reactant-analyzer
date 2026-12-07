// oracle: react=converges
// #471's twin: the closure the slot holds runs only from a click.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const [s] = useState({ tick: () => setN(Math.random()) });
  return <button onClick={() => s.tick()}>{n}</button>;
}
