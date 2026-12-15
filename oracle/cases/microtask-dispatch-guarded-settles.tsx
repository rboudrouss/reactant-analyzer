// oracle: react=converges
// #526's neighbour: the render stops scheduling the dispatch once the state
// has moved.
import { useReducer } from "react";
export function App() {
  const [s, dispatch] = useReducer((s: number, a: number) => a, 0);
  if (s === 0) Promise.resolve().then(() => dispatch(1));
  return <i>{s}</i>;
}
