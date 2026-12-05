// oracle: react=loop
// #455. `up` is one of two updaters: React calls it and stores 0, so `!s`
// stays true and the render writes again.
import { useState } from "react";

export function App({ c }: { c: boolean }) {
  const [s, setS] = useState(0);
  const up = c ? (p: number) => 0 : (p: number) => 0;
  if (!s) setS(up);
  return <div />;
}
