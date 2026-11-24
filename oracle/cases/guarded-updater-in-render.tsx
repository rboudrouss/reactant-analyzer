// oracle: react=loop
// oracle: known=fn
// found by: oracle fuzz --seed 987054698, program 366 (fn); also seeds 161740063 (445, through an alias) and 495376428 (751, in a child)
// React loops (render-phase) through App; no loop claim on them
// A render-phase update always re-renders, whatever the value: the guard
// stays true and React gives up after its re-render limit. `setS0(0)` under
// the same guard is a Warning; the updater `(prev) => 0` is silent, as if it
// were a same-value write that settles. Same on the stack head (8db74a0).
import { useState } from "react";

export function App() {
  const [s0, setS0] = useState(0);
  if (!s0) {
    setS0((prev) => 0);
  }
  return <div />;
}
