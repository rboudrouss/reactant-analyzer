// oracle: react=converges
// #526's neighbour: the render the dispatch asks for bails out before the
// effects.
import { useEffect, useReducer } from "react";
export function App() {
  const [s, dispatch] = useReducer((s: number, a: number) => s, 0);
  useEffect(() => { Promise.resolve().then(() => dispatch(1)); });
  return <i>{s}</i>;
}
