// oracle: react=loop
// A default written in `getSnapshot` is a new object at each call.
import { useSyncExternalStore } from "react";
const sub = () => () => {};
const entries = new Map<string, { v: number }>();
export function App({ id = "a" }: { id?: string }) {
  const v = useSyncExternalStore(sub, () => entries.get(id) ?? { v: 0 });
  return <i>{v.v}</i>;
}
