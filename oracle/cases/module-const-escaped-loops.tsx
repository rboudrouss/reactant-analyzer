// @file App.tsx
// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #419. The constant read as a value — an argument, here handed through a
// package callback to a function that writes into it — may be changed
// there: after `fill(T)`, the member read is a function that calls the
// callback in the render.
import { useState } from "react";
import { runNow } from "ext";

const T: { run: unknown } = { run: "none" };
runNow(() => fill(T));
function fill(o: { run: unknown }) {
  o.run = (f: () => void) => f();
}

export function App() {
  const [n, setN] = useState(0);
  const run = T.run;
  if (typeof run === "function") run(() => setN(n + 1));
  return <i>{n}</i>;
}
