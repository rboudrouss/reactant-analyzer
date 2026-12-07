// oracle: react=loop
// #471: a write stores its argument into the slot, whichever body makes it:
// the effect's object is what the next render reads and calls.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const [s, setS] = useState<any>({ tick() {} });
  useEffect(() => {
    setS({ tick: () => setN(Math.random()) });
  }, []);
  s.tick();
  return <p>{n}</p>;
}
