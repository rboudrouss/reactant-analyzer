// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #485, the twin: the function hands its argument to code of the program the
// analysis does not follow (a binding the program assigns, #464), which
// calls it: the hand-over is at that inner call.
import { useState } from "react";

let call: any = (g: any) => 0;
call = (g: any) => g();

function pass(p: () => void) {
  call(p);
  return 1;
}

export function App() {
  const [n, setN] = useState(0);
  const a = 1 + pass(() => setN(n + 1));
  return <div>{n}{a}</div>;
}
