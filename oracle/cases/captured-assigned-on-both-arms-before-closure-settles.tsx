// oracle: react=converges
// #531's neighbour: `v` is assigned on both arms before the callback is
// created, and never after: the callback stores what the effect computed.
import { useEffect, useState } from "react";
export function App({ a = true }: { a?: boolean }) {
  const [x, setX] = useState(0);
  useEffect(() => {
    let v: number;
    if (a) v = 1; else v = 2;
    Promise.resolve().then(() => { setX(v); });
  }, [a]);
  return <div>{x}</div>;
}
