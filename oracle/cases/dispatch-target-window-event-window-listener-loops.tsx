// oracle: react=loop
// #428: an event dispatched at the window reaches a window listener: the
// listener writes a fresh object at every run of the effect, which runs
// after every render.
import { useEffect, useState } from "react";

export function App() {
  const [s, setS] = useState({});
  useEffect(() => {
    const h = () => setS({});
    window.addEventListener("ping", h);
    const NativeEvent = window.Event;
    window.dispatchEvent(new NativeEvent("ping"));
    return () => window.removeEventListener("ping", h);
  });
  return <div>{Object.keys(s).length}</div>;
}
