// @file App.tsx
// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #495: a name a barrel forwards (`export { go as run } from "./a"`) is the
// binding the origin exports as `go` (`loud`), not the origin's own `run`.
import { useState } from "react";
import { run } from "./index";

export function App() {
  const [n, setN] = useState(0);
  const r = 1 + run(setN);
  return <i>{n}{r}</i>;
}
// @file index.ts
export { go as run } from "./a";
// @file a.ts
export function run(f: any) {
  return f ? 1 : 0;
}
function loud(f: any) {
  f(Math.random());
  return 1;
}
export { loud as go };
