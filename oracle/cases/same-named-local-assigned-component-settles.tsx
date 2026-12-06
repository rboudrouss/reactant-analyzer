// oracle: react=converges
// #464, the other side: `reset` assigns a local of its own named `Pick`,
// not the module's `Pick`, which stays the component that hands its props
// to a host `<button>`.
import { useState } from "react";

function Pick(props: any) {
  return <button {...props} />;
}
export function reset(Pick: number) {
  Pick = 0;
  return Pick;
}

export function App() {
  const [n, setN] = useState(0);
  return <Pick onClick={() => setN(n + 1)}>{n}</Pick>;
}
