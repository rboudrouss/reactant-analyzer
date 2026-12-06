// oracle: react=converges
// #428: the neighbour of `dispatch-form-reset-onreset-loops` whose form
// listens for `keydown`: a `reset()` fires `reset` only, so the keydown
// listener, registered in an effect that re-runs at every render, runs on a
// user's key press only.
import { useCallback, useEffect, useRef, useState } from "react";

export function App() {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLFormElement>(null);
  const onKeyDown = useCallback(() => setOpen((o) => !o), []);
  useEffect(() => {
    const form = ref.current;
    form?.addEventListener("keydown", onKeyDown);
    form?.reset();
    return () => form?.removeEventListener("keydown", onKeyDown);
  });
  return <form ref={ref}>{open ? "open" : "closed"}</form>;
}
