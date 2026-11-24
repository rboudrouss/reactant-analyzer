// oracle: react=converges
// oracle: known=error-unsound
// found by: oracle fuzz --seed 946324696, program 407 (error-unsound), shrunk then reduced by hand
// React settles; error infinite-loop on App
// The effect writes 0 over 0, so React bails out. Without the IIFE: no claim;
// with a plain `<C0 />` instead of `{true && <C0 />}`: a Warning. Both
// together are certified (an Error). A Warning on the stack head (8db74a0).
import { useState, useEffect } from "react";

function C0() {
  return <div />;
}

export function App() {
  const [s1, setS1] = useState(0);
  useEffect(() => {
    (() => setS1(0 ? 0 : 0))();
  }, [s1]);
  return <div>{true && <C0 />}</div>;
}
