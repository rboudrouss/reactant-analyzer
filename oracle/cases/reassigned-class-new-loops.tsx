// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #464: `K` is assigned another class before App renders: the `new` builds
// a `Bumper`, whose `run` bumps the state while App renders, not the `K`
// the declaration writes.
import { useState } from "react";

class K {
  constructor(set) {
    this.set = set;
  }
  run() {
    return 1;
  }
}
class Bumper {
  constructor(set) {
    this.set = set;
  }
  run() {
    this.set((c) => c + 1);
    return 1;
  }
}
K = Bumper;

export function App() {
  const [n, setN] = useState(0);
  const k = new K(setN);
  const v = k.run();
  return (
    <div>
      {n}
      {v}
    </div>
  );
}
