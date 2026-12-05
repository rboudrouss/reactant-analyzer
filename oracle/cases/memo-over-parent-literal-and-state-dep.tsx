// oracle: react=converges
// found by: oracle fuzz --seed 351439869, program 222 (error-unsound), shrunk then reduced by hand
// React settles; a Warning on C0 since #446 (an Error before: error-unsound)
// `p0` is a fresh object per render of App, which renders once; `s1` is never
// written. So the memo is stable across C0's re-render and the effect runs
// once. The proof that the memo recomputes at every render of C0 took `s1`
// as a dep new at each, because it holds no reference: a number is the same
// value at every render.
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
