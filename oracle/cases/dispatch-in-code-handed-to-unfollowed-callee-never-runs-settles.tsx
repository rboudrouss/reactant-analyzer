// oracle: react=converges
// oracle: default=tn
// oracle: warnUnfollowedHandOvers=fp
// #507, the neighbour: the same program, but the callee the closure is handed
// to never calls it. The analysis does not follow `run`, so it cannot tell
// the two apart: the row that says so is an Info by default, a Warning when
// the option asks for the program's hand-overs as such.
import { useEffect, useState } from "react";

let run: any = (cb: () => void) => {};
run = (cb: () => void) => undefined;

export function App() {
  const [n, setN] = useState<unknown>(0);
  const [, setMounted] = useState(false);
  useEffect(() => {
    const h = () => setN({});
    window.addEventListener("ping", h);
    setMounted(true);
    return () => window.removeEventListener("ping", h);
  }, []);
  run(() => window.dispatchEvent(new window.Event("ping")));
  return <div>{String(!!n)}</div>;
}
