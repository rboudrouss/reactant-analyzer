// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #485, the twin: a closure of the component keeps its argument in a `let` of
// the render, which the render calls afterwards.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  let saved = () => {};
  const keep = (p: () => void) => {
    saved = p;
    return 1;
  };
  const a = 1 + keep(() => setN(n + 1));
  saved();
  return <div>{n}{a}</div>;
}
