// oracle: react=loop
// #428: an effect that runs after every commit aborts a controller whose
// signal's `abort` listener writes a new object. `abort()` fires `abort` at
// the signal before it returns (DOM, "run the abort steps": "Fire an event
// named abort at signal"), so the effect's run re-renders.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState<unknown>(0);
  useEffect(() => {
    const controller = new AbortController();
    controller.signal.addEventListener("abort", () => setN({}));
    controller.abort();
  });
  return <p>{String(!!n)}</p>;
}
