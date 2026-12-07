// oracle: react=loop
// #483's neighbour: the element is built once and returned under a wrapper
// whose type the parent's state picks; the child's deps are its own state,
// but each write moves it under another element: a remount.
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
  const el = <Child onAdd={setN} />;
  if (n % 2 === 1) return <section>{el}</section>;
  return <div>{el}</div>;
}
