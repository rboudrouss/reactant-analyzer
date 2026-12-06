// oracle: react=loop
// #468: a lazy initializer runs during the mount render; what it hands to a
// package's code is kept there, and the render calls what came back.
import { useState } from "react";
import { runNow } from "ext";

export function App() {
  const [n, setN] = useState(0);
  const [k] = useState(() =>
    runNow(() => ({ run: () => setN((c: number) => c + 1) })),
  );
  k.run();
  return <div>{n}</div>;
}
