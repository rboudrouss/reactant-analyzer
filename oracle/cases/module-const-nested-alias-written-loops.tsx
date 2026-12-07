// @file App.tsx
// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #419. A nested object of the constant, bound to another name and written
// through it: the member read off the constant is the function written.
import { useState } from "react";

const T: { color: { red: unknown } } = { color: { red: "none" } };
const c = T.color;
c.red = (f: () => void) => f();

export function App() {
  const [n, setN] = useState(0);
  const red = T.color.red;
  if (typeof red === "function") red(() => setN(n + 1));
  return <i>{n}</i>;
}
