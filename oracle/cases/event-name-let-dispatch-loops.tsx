// oracle: react=loop
// #419: a listener's name in a module `let` the program reassigns is not its
// initial value: the effect dispatches the name the `let` holds by then, which
// the listener hears, counting the state up at every commit.
import { useEffect, useState } from "react";

let NAME = "first";
NAME = "second";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    const on = () => setN((k) => k + 1);
    window.addEventListener(NAME, on);
    return () => window.removeEventListener(NAME, on);
  }, []);
  useEffect(() => {
    window.dispatchEvent(new window.Event("second"));
  });
  return <i>{n}</i>;
}
