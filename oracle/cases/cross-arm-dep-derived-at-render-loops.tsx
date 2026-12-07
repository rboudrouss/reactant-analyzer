// oracle: react=loop
// #483's neighbour: the dep is the child's own state, but the child's render
// copies the parent's state into it, so the parent's re-render moves it.
import { useEffect, useState } from "react";

function Child({ n, onAdd }: { n: number; onAdd: (f: (v: number) => number) => void }) {
  const [m, setM] = useState(n);
  if (m !== n) setM(n);
  useEffect(() => {
    onAdd((v) => v + 1);
  }, [m]);
  return null;
}

export function App() {
  const [n, setN] = useState(0);
  return <Child n={n} onAdd={setN} />;
}
