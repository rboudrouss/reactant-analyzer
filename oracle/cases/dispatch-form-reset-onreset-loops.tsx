// oracle: react=loop
// #428: an effect that runs after every commit resets the form, whose
// `onReset` writes a new object. `form.reset()` fires `reset` before it
// returns (HTML, "reset the form element": "firing an event named reset at
// form"), so the effect's run re-renders. (jsdom 30.1.3 fires it from
// `reset()` in a container no document holds, `HTMLFormElement-impl.js`.)
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState<unknown>(0);
  const ref = useRef<HTMLFormElement>(null);
  useEffect(() => {
    ref.current?.reset();
  });
  return (
    <form ref={ref} onReset={() => setN({})}>
      {String(!!n)}
    </form>
  );
}
