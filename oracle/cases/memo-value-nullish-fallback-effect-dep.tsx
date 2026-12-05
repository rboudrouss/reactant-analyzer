// oracle: react=loop
// found by: oracle fuzz --seed 901071047, program 425 (fn), shrunk then reduced by hand; also seeds 210657794 (91, 569) and 502890289 (92, `m2 || { v: 0 }`)
// React loops (render-budget) through App; an infinite-loop Error since #444 (silent before: fn)
// `m1 ?? { v: 0 }` is a new object at every render, so the effect re-runs and
// writes after each one. `or2` lowers to two bindings of one temporary, the
// memo and the object: a first-wins alias table read it as the memo, held
// while the memo's deps hold. A name is the memo's value only when every
// path binds it to the memo; here it is the join, and the memo is `null`.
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
