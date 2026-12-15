// oracle: react=converges
// #496: the value `useSyncExternalStore` hands back moves with the store, not
// with each render.
import { useEffect, useState, useSyncExternalStore } from "react";

const subscribe = () => () => {};
const getSnapshot = () => 1;

export function App() {
  const value = useSyncExternalStore(subscribe, getSnapshot);
  const [runs, setRuns] = useState(0);
  useEffect(() => {
    setRuns((c) => c + 1);
  }, [value]);
  return <i>{runs}</i>;
}
