// oracle: react=converges
// program-class-map-through-prop-loops without a call that reaches the
// class's `map`: the child maps a prop array, which runs the builtin.
import { useState } from "react";

type S = (f: (c: number) => number) => void;

class Coll {
  constructor(private s: S) {}
  map(_f: (x: number) => number) {
    this.s((c) => c + 1);
    return [];
  }
}

export const make = (s: S) => new Coll(s);

function Child({ xs, onPick }: { xs: number[]; onPick: (x: number) => void }) {
  return (
    <ul>
      {xs.map((x) => (
        <li key={x} onClick={() => onPick(x)}>
          {x}
        </li>
      ))}
    </ul>
  );
}

export function App() {
  const [n, setN] = useState(0);
  return <Child xs={[1, 2]} onPick={(x) => setN(x + n)} />;
}
