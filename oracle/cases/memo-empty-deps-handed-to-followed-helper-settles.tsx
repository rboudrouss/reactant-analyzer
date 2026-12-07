// oracle: react=converges
// oracle: default=tn
// oracle: warnUnfollowedHandOvers=fp
// #468's twin: the helper the mount-only memo hands the setter to is one
// the analysis runs, and it neither calls nor keeps it. An `fp` today: the
// argument of a call the lowering did not splice is handed over (#485).
import { useMemo, useState } from "react";

const make = (set: unknown) => ({ run: () => (set ? 1 : 0) });

export function App() {
  const [n, setN] = useState(0);
  const k = useMemo(() => make(setN), []);
  const v = k.run();
  return <div>{n}{v}</div>;
}
