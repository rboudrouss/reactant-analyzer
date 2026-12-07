// oracle: react=loop
// #483's neighbour: `Form` calls the function `App` writes while it renders,
// under a key its state sets. The child's deps are its own state, but each
// write builds it under a new key: a remount, and its effect runs again.
import { useEffect, useState } from "react";

function Loud({ onX }: { onX: (f: (n: number) => number) => void }) {
  const [t, setT] = useState(0);
  useEffect(() => {
    onX((v) => v + 1);
  }, [t]);
  return <button onClick={() => setT(t + 1)}>+</button>;
}

function Form({ children }: { children: (set: (f: (n: number) => number) => void) => any }) {
  const [s, setS] = useState(0);
  return <div key={s}>{children(setS)}</div>;
}

export function App() {
  return <Form>{(set) => <Loud onX={set} />}</Form>;
}
