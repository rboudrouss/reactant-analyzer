// oracle: react=loop
// oracle: known=fn #471
// React keeps the slot's initial value and hands it back at every read: the
// closure it holds is called while the component renders.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const [api] = useState({ tick: () => setN(Math.random()) });
  api.tick();
  return <p>{n}</p>;
}
