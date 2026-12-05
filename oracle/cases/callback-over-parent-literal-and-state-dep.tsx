// oracle: react=converges
// The `useCallback` form of memo-over-parent-literal-and-state-dep.tsx
// (#446): the callback keeps its identity across C0's own re-render.
import { useState, useEffect, useCallback } from "react";

function C0({ p0 }) {
  const [s0, setS0] = useState(2);
  const [s1] = useState(1);
  const m = useCallback(() => 0, [p0, s1]);
  useEffect(() => {
    setS0(s0 + 2);
  }, [m]);
  return <div />;
}

export function App() {
  return <C0 p0={{ v: 0 }} />;
}
