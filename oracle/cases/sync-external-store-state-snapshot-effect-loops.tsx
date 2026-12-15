// oracle: react=loop
// #496: a snapshot that is the program's own state moves when the state does, so
// an effect on it that writes a new object into that state renders again.
import { useEffect, useState, useSyncExternalStore } from "react";

export function App() {
  const [s0, setS0] = useState({ v: 0 });
  const snap = useSyncExternalStore(() => () => {}, () => s0);
  useEffect(() => {
    setS0({ v: 1 });
  }, [snap]);
  return <div />;
}
