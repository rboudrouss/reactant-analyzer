// oracle: react=loop
// found by: oracle fuzz --seed 628894964, program 283 (fn), shrunk then reduced by hand; seed 559963556 (664) is a neighbour
// React loops (render-budget) through App; a false negative on 1bb4def
// Each ingredient alone keeps the Warning: the `defer`, the `0 ? 0 :` arm, the
// `{0 && <C0 />}` child. The three together were silent on 1bb4def; a
// Warning since the #300–#396 stack (872b016).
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
