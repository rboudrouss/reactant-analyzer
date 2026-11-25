// oracle: react=loop
// oracle: known=fn
// found by: oracle fuzz --seed 901071047, program 425 (fn), shrunk then reduced by hand; also seeds 210657794 (91, 569) and 502890289 (92, `m2 || { v: 0 }`)
// React loops (render-budget) through App; no loop claim on them
// `m1 ?? { v: 0 }` is a new object at every render, so the effect re-runs and
// writes after each one. A `useMemo` value on one side of the fallback is read
// as keeping the whole value stable: the same with `0 ? m1 : { v: 0 }` and
// `(0 ? m1 : null) ?? { v: 0 }`, and with a plain `s0 + 1` write. A constant,
// a state value or `ref.current` in place of the memo keeps the claim (an
// Error or a Warning); a memoized fallback settles.
import { useState, useEffect, useMemo } from "react";

export function App() {
  const [s0, setS0] = useState(0);
  const m1 = useMemo(() => null, []);
  const or2 = m1 ?? { v: 0 };
  useEffect(() => {
    setS0((prev) => prev + 1);
  }, [or2]);
  return <div />;
}
