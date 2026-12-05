// oracle: react=loop
// found by: oracle fuzz --seed 987904086, program 156 (fn), `s0 ? 0 : true && setS0((prev) => 0)` reduced by hand
// React loops (render-phase) through App; a setter-in-render Warning since #443 (silent before: fn)
// The expression form of guarded-updater-in-render.tsx: the same updater
// under `&&` (or `s0 ? 0 : …`) instead of an `if`. A Warning on 1bb4def only
// because the name-table scan found no argument in the lowered `t =
// setS0(…)`, so no settling proof ran; since 05eaf7c (#332) the row carries
// the argument, and the proof read the updater as the value stored.
import { useState } from "react";

export function App() {
  const [s0, setS0] = useState(0);
  !s0 && setS0((prev) => 0);
  return <div />;
}
