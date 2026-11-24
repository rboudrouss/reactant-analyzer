// oracle: react=converges
// oracle: known=error-unsound
// found by: oracle fuzz --seed 351439869, program 222 (error-unsound), shrunk then reduced by hand
// React settles; error infinite-loop on C0
// `p0` is a fresh object per render of App, which renders once; `s1` is never
// written. So the memo is stable across C0's re-render and the effect runs
// once. A memo over `[p0]` alone, or the effect over `[p0, s1]` directly, is a
// Warning; the memo over both deps is certified (an Error). Same on the stack
// head (8db74a0) and with `useCallback`. Next to #199.
import { useState, useEffect, useMemo } from "react";

function C0({ p0 }) {
  const [s0, setS0] = useState(2);
  const [s1] = useState(1);
  const m = useMemo(() => ({}), [p0, s1]);
  useEffect(() => {
    setS0(s0 + 2);
  }, [m]);
  return <div />;
}

export function App() {
  return <C0 p0={{ v: 0 }} />;
}
