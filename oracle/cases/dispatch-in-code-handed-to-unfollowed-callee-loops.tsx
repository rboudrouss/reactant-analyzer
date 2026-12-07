// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #507: the closure the render hands to `run`, a binding the program assigns
// and the analysis does not follow, dispatches the event the listener hears:
// `run` calls it in the render, the listener stores a new object, and every
// render does it again. A dispatch in code handed to such a callee is the
// same disclosure as a setter handed to it.
import { useEffect, useState } from "react";

let run: any = (cb: () => void) => {};
run = (cb: () => void) => cb();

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
