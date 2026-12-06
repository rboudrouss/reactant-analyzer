// oracle: react=converges
// #428: the neighbour of `dispatch-abort-controller-listener-loops` whose
// program also listens for `keydown`: an `abort()` fires `abort` only, so
// the keydown listener, registered in an effect that re-runs at every render,
// runs on a user's key press only.
import { useCallback, useEffect, useState } from "react";

export function App() {
  const [open, setOpen] = useState(false);
  const onKeyDown = useCallback(() => setOpen((o) => !o), []);
  useEffect(() => {
    document.addEventListener("keydown", onKeyDown);
    const controller = new AbortController();
    controller.abort();
    return () => document.removeEventListener("keydown", onKeyDown);
  });
  return <p>{open ? "open" : "closed"}</p>;
}
