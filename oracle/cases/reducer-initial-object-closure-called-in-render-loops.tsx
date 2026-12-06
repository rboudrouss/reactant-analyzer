// oracle: react=loop
// #471: `useReducer`'s initial state is the slot's until a dispatch, handed
// back at every read like `useState`'s.
import { useReducer, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const [s] = useReducer((x: any) => x, { tick: () => setN(Math.random()) });
  s.tick();
  return <p>{n}</p>;
}
