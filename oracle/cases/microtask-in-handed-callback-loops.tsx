// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=disclosed
// #506: a callback handed to a package that runs it in the render, which
// schedules the write on a microtask: the microtask runs in the turn of the
// code that scheduled it, so the write is the package hand-over's (it was
// read as a later turn, and nothing was reported).
import { useState } from "react";
import { runNow } from "ext";

export function App() {
  const [n, setN] = useState(0);
  runNow(() => {
    Promise.resolve().then(() => setN(Math.random()));
  });
  return <i>{n}</i>;
}
