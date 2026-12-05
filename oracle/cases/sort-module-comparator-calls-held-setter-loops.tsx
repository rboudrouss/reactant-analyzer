// oracle: react=loop
// #433's neighbour. A module comparator calls the setter the render stored
// in a module binding: `sort` runs it in the render.
import { useState } from "react";

type S = (f: (c: number) => number) => void;

let held: S | null = null;

function cmp(a: number, b: number) {
  held?.((c) => c + 1);
  return a - b;
}

export function App() {
  const [n, setN] = useState(0);
  held = setN;
  [2, 1].sort(cmp);
  return <div>{n}</div>;
}
