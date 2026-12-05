// oracle: react=converges
// The twin of memo-value-nullish-fallback-effect-dep.tsx (#444): the memo
// holds an object, never nullish, so `m1 ?? { v: 0 }` is the memo at every
// render and the effect runs once.
import { useState, useEffect, useMemo } from "react";

export function App() {
  const [s0, setS0] = useState(0);
  const m1 = useMemo(() => ({ v: 1 }), []);
  const or2 = m1 ?? { v: 0 };
  useEffect(() => {
    setS0((prev) => prev + 1);
  }, [or2]);
  return <div />;
}
