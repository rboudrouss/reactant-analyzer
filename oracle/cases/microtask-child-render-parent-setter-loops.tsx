// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #506: a child's render schedules a write of its parent's state.
import { useState } from "react";

function Child({ onValue }: { onValue: (v: number) => void }) {
  Promise.resolve().then(() => onValue(Math.random()));
  return null;
}

export function App() {
  const [n, setN] = useState(0);
  return <div>{n}<Child onValue={setN} /></div>;
}
