// oracle: react=loop
// The neighbour of memo-value-nullish-fallback-effect-dep.tsx (#444): the
// memo returns a prop the root never passes, so `m1 ?? { v: 0 }` is a new
// object at every render. The analysis cannot tell the prop is absent: a
// Warning.
import { useState, useEffect, useMemo } from "react";

export function App(props: { x?: object }) {
  const [s0, setS0] = useState(0);
  const m1 = useMemo(() => props.x, [props.x]);
  const or2 = m1 ?? { v: 0 };
  useEffect(() => {
    setS0((prev) => prev + 1);
  }, [or2]);
  return <div />;
}
