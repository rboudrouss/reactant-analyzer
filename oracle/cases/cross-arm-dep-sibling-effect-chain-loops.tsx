// oracle: react=loop
// #483's neighbour: the dep is a state of the middle component, which a
// sibling's effect copies from the top's state: the top's re-render moves
// it through that effect.
import { useEffect, useState } from "react";

function Sibling({ n, onM }: { n: number; onM: (v: number) => void }) {
  useEffect(() => {
    onM(n);
  }, [n]);
  return null;
}

function Child({ m, onAdd }: { m: number; onAdd: (f: (v: number) => number) => void }) {
  const [t, setT] = useState(0);
  useEffect(() => {
    onAdd((v) => v + 1);
  }, [t, m]);
  return <button onClick={() => setT(t + 1)}>{m}</button>;
}

function Mid({ n, onAdd }: { n: number; onAdd: (f: (v: number) => number) => void }) {
  const [m, setM] = useState(-1);
  return (
    <>
      <Sibling n={n} onM={setM} />
      <Child m={m} onAdd={onAdd} />
    </>
  );
}

export function App() {
  const [n, setN] = useState(0);
  return <Mid n={n} onAdd={setN} />;
}
