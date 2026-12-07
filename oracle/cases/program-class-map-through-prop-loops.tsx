// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #347, #452. The child calls `map` of a program class's instance its
// parent keeps in state: the method, not the array builtin, runs, and calls
// the parent's setter, the parameter property `s` (#502), in the child's
// render.
import { useState } from "react";

type S = (f: (c: number) => number) => void;

class Coll {
  constructor(private s: S) {}
  map(_f: (x: number) => number) {
    this.s((c) => c + 1);
    return [];
  }
}

function Child({ b }: { b: Coll }) {
  b.map((x) => x);
  return <div />;
}

export function App() {
  const [n, setN] = useState(0);
  const [b] = useState(() => new Coll(setN));
  return (
    <div>
      {n}
      <Child b={b} />
    </div>
  );
}
