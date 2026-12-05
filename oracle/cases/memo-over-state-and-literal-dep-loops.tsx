// oracle: react=loop
// The neighbour of memo-over-parent-literal-and-state-dep.tsx (#446): a dep
// the child allocates makes the memo new at every render of the child, so
// the effect re-runs and steps `s0` after each one.
import { useState, useEffect, useMemo } from "react";

export function App() {
  const [s0, setS0] = useState(2);
  const [s1] = useState(1);
  const m = useMemo(() => ({}), [s1, {}]);
  useEffect(() => {
    setS0(s0 + 2);
  }, [m]);
  return <div />;
}
