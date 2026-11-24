// oracle: react=loop
// oracle: known=fn
// found by: oracle fuzz --seed 628894964, program 283 (fn), shrunk then reduced by hand; seed 559963556 (664) is a neighbour
// React loops (render-budget) through App; no loop claim on them
// Each ingredient alone keeps the Warning: the `defer`, the `0 ? 0 :` arm, the
// `{0 && <C0 />}` child. The three together are silent. A Warning on the stack
// head (8db74a0).
import { useState, useEffect } from "react";
import { defer } from "ext";

function C0() {
  return <div />;
}

export function App() {
  const [s0, setS0] = useState(2);
  useEffect(() => {
    defer(() => setS0(0 ? 0 : s0 + 1));
  }, [s0]);
  return <div>{0 && <C0 />}</div>;
}
