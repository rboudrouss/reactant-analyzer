// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #506: a memo recomputed at every render schedules the write.
import { useMemo, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const v = useMemo(() => {
    Promise.resolve().then(() => setN(Math.random()));
    return n;
  }, [n]);
  return <i>{v}</i>;
}
