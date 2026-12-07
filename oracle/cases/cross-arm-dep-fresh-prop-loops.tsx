// oracle: react=loop
// #483's neighbour: the parent builds a new object at each render and hands
// it down; the child's effect depends on it and bumps the parent's state.
import { useEffect, useState } from "react";

function Child({ opts, onAdd }: { opts: { a: number }; onAdd: (f: (n: number) => number) => void }) {
  useEffect(() => {
    onAdd((n) => n + 1);
  }, [opts]);
  return null;
}

export function App() {
  const [n, setN] = useState(0);
  return (
    <div>
      {n}
      <Child opts={{ a: 1 }} onAdd={setN} />
    </div>
  );
}
