// oracle: react=converges
// oracle: known=error-unsound
// found by: oracle fuzz --seed 594823936, program 654 (error-unsound), shrunk then reduced by hand
// React settles; error cross-setter-in-render on C0
// The C0 that would write App's state is behind `p0 &&`, and C1 never gets
// `p0`: it is never mounted. The other C0 gets a function that writes
// nothing. A Warning on the stack head (8db74a0).
import { useState } from "react";

function C0({ on0 }) {
  on0(0);
  return <div />;
}

function C1({ p0, on1 }) {
  return (
    <div>
      <C0 on0={(x) => 0} />
      {p0 && <C0 on0={on1} />}
    </div>
  );
}

export function App() {
  const [s0, setS0] = useState(0);
  return <C1 on1={(x) => setS0(2)} />;
}
