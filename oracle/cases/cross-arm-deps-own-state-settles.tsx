// oracle: react=converges
// #483: the child's effect bumps the parent's state through a prop, but its
// only dep is the child's own state, which the parent's re-render does not
// move: the effect runs once.
import { useEffect, useState } from "react";

function Child({ onAdd }: { onAdd: (f: (n: number) => number) => void }) {
  const [t, setT] = useState(0);
  useEffect(() => {
    onAdd((n) => n + 1);
  }, [t]);
  return <button onClick={() => setT(t + 1)}>+</button>;
}

export function App() {
  const [n, setN] = useState(0);
  return (
    <div>
      {n}
      <Child onAdd={setN} />
    </div>
  );
}
