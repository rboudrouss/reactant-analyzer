// oracle: react=converges
// oracle: known=error-unsound
// found by: oracle fuzz --seed 496677051, program 372 (error-unsound); also seeds 853540576 (588) and 145955862 (627)
// React settles; error cross-setter-in-render on Child
// The child writes 1 over the parent's 1 during render: React's eager
// bail-out drops the update, so nothing re-renders and React does not warn.
// The Error is certified without the same-value case. Same on the stack head
// (8db74a0).
import { useState } from "react";

function Child({ onRender }) {
  onRender(1);
  return <div />;
}

export function App() {
  const [n, setN] = useState(1);
  return <Child onRender={setN} />;
}
