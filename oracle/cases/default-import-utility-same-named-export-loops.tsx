// @file App.tsx
// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #495: a default import is the file's default (`loud`, a default export the
// analysis does not follow), never the binding the file exports under the
// importing name (`run`, which calls nothing).
import { useState } from "react";
import run from "./a";

export function App() {
  const [n, setN] = useState(0);
  const r = 1 + run(setN);
  return <i>{n}{r}</i>;
}
// @file a.ts
export function run(f: any) {
  return f ? 1 : 0;
}
export default function loud(f: any) {
  f(Math.random());
  return 1;
}
