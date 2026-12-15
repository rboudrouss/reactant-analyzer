// oracle: react=loop
// The snapshot is a member of a literal the call builds, under a key only the render knows.
import { useSyncExternalStore } from "react";
const sub = () => () => {};
export function App({ left = true }: { left?: boolean }) {
  const v = useSyncExternalStore(sub, () => ({ a: { v: 0 }, b: { v: 1 } })[left ? "a" : "b"]);
  return <i>{v.v}</i>;
}
