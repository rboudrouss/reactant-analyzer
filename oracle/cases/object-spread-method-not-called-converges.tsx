// oracle: react=converges
// #530, the precision side: an object spread copies a method without calling
// it.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const source = {
    bump() {
      setN(n + 1);
    },
  };
  const copy = { ...source };
  return <div>{n}{typeof copy.bump}</div>;
}
