// oracle: react=loop
// oracle: known=fn
// found by: oracle fuzz --seed 987904086, program 156 (fn), `s0 ? 0 : true && setS0((prev) => 0)` reduced by hand
// React loops (render-phase) through App; no loop claim on them
// The expression form of guarded-updater-in-render.tsx: the same updater
// under `&&` (or `s0 ? 0 : …`) instead of an `if`. A Warning on 1bb4def,
// silent since 05eaf7c (#332, setter-in-render reads the call relation): a
// regression, where the `if` form was already silent. `setS0(0)` in its place
// keeps the Warning.
import { useState } from "react";

export function App() {
  const [s0, setS0] = useState(0);
  !s0 && setS0((prev) => 0);
  return <div />;
}
