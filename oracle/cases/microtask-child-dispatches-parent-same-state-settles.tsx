// oracle: react=converges
// #526's neighbour: the parent renders to run its reducer and keeps its
// state, so the child, which schedules the dispatch, is not rendered again.
import { useReducer } from "react";
function Child({ send }: { send: (a: number) => void }) {
  Promise.resolve().then(() => send(1));
  return null;
}
export function App() {
  const [s, dispatch] = useReducer((s: number, a: number) => s, 0);
  return <i><Child send={dispatch} />{s}</i>;
}
