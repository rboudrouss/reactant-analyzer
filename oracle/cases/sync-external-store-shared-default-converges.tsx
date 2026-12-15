// oracle: react=converges
// The twin of `sync-external-store-default-object-loops`: one default for every call.
import { useSyncExternalStore } from "react";
const sub = () => () => {};
const entries = new Map<string, { v: number }>();
const EMPTY = { v: 0 };
export function App({ id = "a" }: { id?: string }) {
  const v = useSyncExternalStore(sub, () => entries.get(id) ?? EMPTY);
  return <i>{v.v}</i>;
}
