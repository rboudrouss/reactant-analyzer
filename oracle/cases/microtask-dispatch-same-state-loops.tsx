// oracle: react=loop
// #526: a dispatch has no eager bailout: React renders the component to run
// the reducer, and that render schedules the next dispatch.
import { useReducer } from "react";
export function App() {
  const [s, dispatch] = useReducer((s: number, a: number) => s, 0);
  Promise.resolve().then(() => dispatch(1));
  return <i>{s}</i>;
}
