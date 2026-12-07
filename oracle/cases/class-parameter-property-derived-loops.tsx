// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// In a derived class the parameter property is written when `super(…)`
// returns.
import { useState } from "react";

type S = (f: (c: number) => number) => void;

class Base {
  tag = "base";
}

class Counter extends Base {
  constructor(protected s: S) {
    super();
  }
  run() {
    this.s((c) => c + 1);
  }
}

export function App() {
  const [n, setN] = useState(0);
  new Counter(setN).run();
  return <div>{n}</div>;
}
