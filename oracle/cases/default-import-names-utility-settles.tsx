// @file App.tsx
// oracle: react=converges
// oracle: default=tn
// oracle: warnUnfollowedHandOvers=tn
// #495's twin: the file's default is a utility (`export default quiet`) that
// calls nothing; the same-named export `run` would loop. The default runs.
import { useState } from "react";
import run from "./a";

export function App() {
  const [n, setN] = useState(0);
  const r = 1 + run(setN);
  return <i>{n}{r}</i>;
}
// @file a.ts
export function run(f: any) {
  f(Math.random());
  return 1;
}
function quiet(f: any) {
  return f ? 1 : 0;
}
export default quiet;
