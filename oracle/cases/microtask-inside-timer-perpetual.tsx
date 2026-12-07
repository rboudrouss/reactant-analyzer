// oracle: react=perpetual
// #506's twin: a microtask a timer callback schedules runs on the timer's
// turn, not the render's: as the timer itself, perpetual, no claim needed.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  setTimeout(() => {
    Promise.resolve().then(() => setN(Math.random()));
  }, 0);
  return <i>{n}</i>;
}
