// oracle: react=converges
// #526's neighbour: the memo's body runs once, so its dispatch does.
import { useMemo, useReducer } from "react";
export function App() {
  const [s, dispatch] = useReducer((s: number, a: number) => s, 0);
  useMemo(() => { Promise.resolve().then(() => dispatch(1)); }, []);
  return <i>{s}</i>;
}
