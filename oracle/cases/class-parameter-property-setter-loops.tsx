// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// A TypeScript parameter property (`constructor(private s)`) is written on
// the instance as the constructor starts: the method the render calls reads
// it and calls the setter.
import { useState } from "react";

type S = (f: (c: number) => number) => void;

class Counter {
  constructor(private s: S) {}
  run() {
    this.s((c) => c + 1);
  }
}

export function App() {
  const [n, setN] = useState(0);
  const k = new Counter(setN);
  k.run();
  return <div>{n}</div>;
}
