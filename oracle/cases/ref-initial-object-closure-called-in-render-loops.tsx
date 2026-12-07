// oracle: react=loop
// #471's neighbour, placed already (#268): a ref's initial object, whose
// closure the render calls through `current`.
import { useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const r = useRef({ tick: () => setN(Math.random()) });
  r.current.tick();
  return <p>{n}</p>;
}
