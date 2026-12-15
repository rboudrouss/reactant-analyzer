// oracle: react=converges
// #531's neighbour: the cleanup's `cancelled = true` is a later write the
// async body reads, and the effect runs once.
import { useEffect, useState } from "react";
const load = async () => 1;
export function App() {
  const [x, setX] = useState(0);
  useEffect(() => {
    let cancelled = false;
    (async () => { const v = await load(); if (!cancelled) setX(v); })();
    return () => { cancelled = true; };
  }, []);
  return <div>{x}</div>;
}
