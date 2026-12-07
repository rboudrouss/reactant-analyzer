// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// The same function rendered as an element: its body is the child's render,
// a placed write of the parent's setter (#492).
import { useState } from "react";

function Loud(p: any) {
  p.on(Math.random());
  return null;
}

export function App() {
  const [n, setN] = useState(0);
  return <div>{n}<Loud on={setN} /></div>;
}
