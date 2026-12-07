// @file App.tsx
// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #495 at statement level: the splice inlined the same-named export, which
// calls nothing, and the loop through the default was silent.
import { useState } from "react";
import run from "./a";

export function App() {
  const [n, setN] = useState(0);
  run(setN);
  return <i>{n}</i>;
}
// @file a.ts
export function run(f: any) {
  return f ? 1 : 0;
}
export default function loud(f: any) {
  f(Math.random());
  return 1;
}
