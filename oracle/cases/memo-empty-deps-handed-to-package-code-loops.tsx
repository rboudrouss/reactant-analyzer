// oracle: react=loop
// #468: what a mount-only memo's body hands to a package's code is handed
// there as in the render: `runNow` calls the factory and returns the object
// it builds, whose closure the render calls.
import { useMemo, useState } from "react";
import { runNow } from "ext";

export function App() {
  const [n, setN] = useState(0);
  const k = useMemo(
    () => runNow(() => ({ run: () => setN((c: number) => c + 1) })),
    [],
  );
  k.run();
  return <div>{n}</div>;
}
