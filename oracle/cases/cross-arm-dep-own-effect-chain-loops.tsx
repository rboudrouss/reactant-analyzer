// oracle: react=loop
// #483's neighbour: the dep is the child's own state, which another effect
// of the child copies from the parent's state: the loop runs through both
// effects, a cycle of the churn graph.
import { useEffect, useState } from "react";

function Child({ n, onAdd }: { n: number; onAdd: (f: (v: number) => number) => void }) {
  const [m, setM] = useState(-1);
  useEffect(() => {
    setM(n);
  }, [n]);
  useEffect(() => {
    onAdd((v) => v + 1);
  }, [m]);
  return null;
}

export function App() {
  const [n, setN] = useState(0);
  return <Child n={n} onAdd={setN} />;
}
