// oracle: react=loop
// #485, the twin: the function keeps its argument in a module variable the
// render calls afterwards.
import { useState } from "react";

let saved: null | (() => void) = null;

function keep(p: () => void) {
  saved = p;
  return 1;
}

export function App() {
  const [n, setN] = useState(0);
  const a = 1 + keep(() => setN(n + 1));
  if (saved) saved();
  return <div>{n}{a}</div>;
}
