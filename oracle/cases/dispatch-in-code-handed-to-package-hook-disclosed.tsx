// oracle: react=loop
// #507: the closure handed to a package's hook, which calls it after every
// commit, dispatches the event the listener hears: the listener stores a new
// object and every commit does it again. The analysis does not see the
// package, so the row of that dispatch is an Info whatever the reading.
import { useEffect, useState } from "react";
import { useRun } from "ext";

export function App() {
  const [n, setN] = useState<unknown>(0);
  useEffect(() => {
    const h = () => setN({});
    window.addEventListener("ping", h);
    return () => window.removeEventListener("ping", h);
  }, []);
  useRun(() => window.dispatchEvent(new window.Event("ping")));
  return <div>{String(!!n)}</div>;
}
