// oracle: react=converges
// #483: the grandparent's setter reaches the child through the middle
// component; the child's effect depends only on its own state, which no
// re-render above moves.
import { useEffect, useState } from "react";

function Child({ onAdd }: { onAdd: (f: (v: number) => number) => void }) {
  const [t, setT] = useState(0);
  useEffect(() => {
    onAdd((v) => v + 1);
  }, [t]);
  return <button onClick={() => setT(t + 1)}>+</button>;
}

function Mid({ onAdd }: { onAdd: (f: (v: number) => number) => void }) {
  return <Child onAdd={onAdd} />;
}

export function App() {
  const [g, setG] = useState(0);
  return (
    <div>
      {g}
      <Mid onAdd={setG} />
    </div>
  );
}
