// oracle: react=loop
// A `getSnapshot` that returns a new object each call is never `Object.is` equal to the last (#496).
import { useSyncExternalStore } from "react";
const sub = () => () => {};
export function App() {
  const v = useSyncExternalStore(sub, () => ({ a: 1 }));
  return <i>{v.a}</i>;
}
