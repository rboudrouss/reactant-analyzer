// oracle: react=converges
// found by: oracle fuzz --seed 496677051, program 372 (error-unsound); also seeds 853540576 (588) and 145955862 (627); on 872b016, seed 546538054 (292, the parent's handler `(x) => setS0(s0)` ignores the argument)
// React settles; a Warning on Child since #447 (an Error before: error-unsound)
// The child writes 1 over the parent's 1 during render: React's eager
// bail-out drops the update, so nothing re-renders and React does not warn.
// The Error was certified without the same-value case, on main up to #447.
import { useState } from "react";

function Child({ onRender }) {
  onRender(1);
  return <div />;
}

export function App() {
  const [n, setN] = useState(1);
  return <Child onRender={setN} />;
}
