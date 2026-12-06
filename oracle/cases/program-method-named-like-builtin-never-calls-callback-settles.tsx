// oracle: react=converges
// oracle: default=tn
// oracle: warnUnfollowedHandOvers=fp
// #347. The object's own `forEach` never calls its callback, which writes
// state: nothing writes in the render. The builtin's timing is not read: the
// callback is an argument of a program method, handed as any is.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const o = {
    forEach(_cb: () => void) {
      return 0;
    },
  };
  o.forEach(() => setN((c) => c + 1));
  return <div>{n}</div>;
}
