// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// A function an element renders (#492) and the render also calls as a
// function: an uppercase name is no utility, so the call is not followed and
// the setter is handed over there.
import { useState } from "react";

function Loud(p: any) {
  p.on(Math.random());
  return null;
}

export function App() {
  const [n, setN] = useState(0);
  const r = 1 + (Loud({ on: setN }) ? 1 : 0);
  return <div>{n}{r}</div>;
}
