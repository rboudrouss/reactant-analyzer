// oracle: react=converges
// #455's neighbour. An object is no updater: the slot holds it, `!s` dies,
// and the render settles.
import { useState } from "react";

export function App() {
  const [s, setS] = useState<{ a: number } | null>(null);
  const cfg = { a: 1 };
  if (!s) setS(cfg);
  return <div>{s ? s.a : 0}</div>;
}
