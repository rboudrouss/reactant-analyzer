// oracle: react=converges
// #531's neighbour: `run` reads `helper`, declared after it; the one
// closure it can call writes the state once.
import { useEffect, useState } from "react";
export function App() {
  const [x, setX] = useState(0);
  const run = () => helper();
  const helper = () => { setX(1); };
  useEffect(() => { run(); }, []);
  return <div>{x}</div>;
}
