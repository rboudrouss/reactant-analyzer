// oracle: react=loop
// #530: an array pattern iterates what it destructures.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const it: any = {
    [Symbol.iterator]() {
      setN(n + 1);
      return [1][Symbol.iterator]();
    },
  };
  const [first] = it;
  return <div>{n}{first}</div>;
}
