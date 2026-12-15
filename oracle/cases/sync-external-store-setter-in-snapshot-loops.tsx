// oracle: react=loop
// Every render calls `getSnapshot`, so a setter in it is a render write (#496).
import { useState, useSyncExternalStore } from "react";
const sub = () => () => {};
export function App() {
  const [n, setN] = useState(0);
  const v = useSyncExternalStore(sub, () => { setN((c) => c + 1); return 1; });
  return <i>{v}{n}</i>;
}
