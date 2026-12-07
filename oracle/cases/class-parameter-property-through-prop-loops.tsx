// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// A parameter property of an instance the parent keeps in state and hands
// to a child, whose render calls the method that reads it.
import { useState } from "react";

type S = (f: (c: number) => number) => void;

class Counter {
  constructor(public readonly s: S) {}
  run() {
    this.s((c) => c + 1);
  }
}

function Child({ k }: { k: Counter }) {
  k.run();
  return <div />;
}

export function App() {
  const [n, setN] = useState(0);
  const [k] = useState(() => new Counter(setN));
  return (
    <div>
      {n}
      <Child k={k} />
    </div>
  );
}
