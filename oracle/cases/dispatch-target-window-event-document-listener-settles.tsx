// oracle: react=converges
// #428's neighbour: an event dispatched at the window never reaches the
// document (DOM's event path is built from the target up, and a window has
// no parent): the document listener runs only on an event of its own. The
// walk no longer reaches it; the program-wide reading of whether some body
// fires `ping` reads a `dispatchEvent`'s receiver as any kind, and the
// fixpoint times the listener by its event alone: a tolerated fp.
import { useEffect, useState } from "react";

export function App() {
  const [s, setS] = useState({});
  useEffect(() => {
    const h = () => setS({});
    document.addEventListener("ping", h);
    const NativeEvent = window.Event;
    window.dispatchEvent(new NativeEvent("ping"));
    return () => document.removeEventListener("ping", h);
  });
  return <div>{Object.keys(s).length}</div>;
}
