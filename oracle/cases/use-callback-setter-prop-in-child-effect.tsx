// oracle: react=loop
// oracle: known=fn #320
// found by: oracle fuzz --seed 946324696, program 415 (fn), shrunk then reduced by hand
// React loops (render-budget) through App, C0; no loop claim on them
// #320's shape with an effect without deps: the child's effect calls the
// parent's `useCallback`, which writes a fresh object. Fixed by c75d217 on the
// unmerged stack (#332).
import { useState, useEffect, useCallback } from "react";

function C0({ on1 }) {
  useEffect(() => {
    on1(0);
  });
  return <div />;
}

export function App() {
  const [s0, setS0] = useState(0);
  const cb2 = useCallback(() => {
    setS0({ v: 0 });
  }, []);
  return <C0 on1={cb2} />;
}
