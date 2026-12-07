// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #506 through a function the analysis runs (#485): its write after the
// `await` is a microtask the render schedules.
import { useState } from "react";

async function run(f: (v: number) => void) {
  await 0;
  f(Math.random());
}

export function App() {
  const [n, setN] = useState(0);
  const r = [run(setN)];
  return <i>{n}{r.length}</i>;
}
