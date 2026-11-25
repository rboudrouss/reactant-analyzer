// oracle: react=converges
// found by: oracle fuzz --seed 946324696, program 407 (error-unsound), shrunk then reduced by hand
// React settles; an Error infinite-loop on App on 1bb4def
// The effect writes 0 over 0, so React bails out. Without the IIFE: no claim;
// with a plain `<C0 />` instead of `{true && <C0 />}`: a Warning. Both
// together were certified (an Error) on 1bb4def; a Warning since the
// #300–#396 stack (872b016).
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
