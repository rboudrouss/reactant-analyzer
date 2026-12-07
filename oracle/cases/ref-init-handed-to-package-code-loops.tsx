// oracle: react=loop
// #468: `useRef`'s initial value is evaluated at every render; what it hands
// to a package's code is kept there, and the render calls what came back.
import { useRef, useState } from "react";
import { runNow } from "ext";

export function App() {
  const [n, setN] = useState(0);
  const r = useRef(runNow(() => ({ run: () => setN((c: number) => c + 1) })));
  r.current.run();
  return <div>{n}</div>;
}
