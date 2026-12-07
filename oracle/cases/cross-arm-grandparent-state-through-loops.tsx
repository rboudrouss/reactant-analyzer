// oracle: react=loop
// #483's neighbour: the grandparent's state and setter both reach the child
// through the middle component, and the child's effect depends on the state.
import { useEffect, useState } from "react";

function Child({ g, onAdd }: { g: number; onAdd: (f: (v: number) => number) => void }) {
  useEffect(() => {
    onAdd((v) => v + 1);
  }, [g]);
  return null;
}

function Mid({ g, onAdd }: { g: number; onAdd: (f: (v: number) => number) => void }) {
  return <Child g={g} onAdd={onAdd} />;
}

export function App() {
  const [g, setG] = useState(0);
  return <Mid g={g} onAdd={setG} />;
}
