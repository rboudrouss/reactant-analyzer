// oracle: react=loop
// #483's neighbour: the provider builds the middle component, which reads
// the context and wraps the child in another element when the provider's
// state changes: the child's deps are its own state, but each write
// remounts it.
import { createContext, useContext, useEffect, useState } from "react";

const Ctx = createContext<number>(0);

function Child({ onAdd }: { onAdd: (f: (n: number) => number) => void }) {
  const [t, setT] = useState(0);
  useEffect(() => {
    onAdd((n) => n + 1);
  }, [t]);
  return <button onClick={() => setT(t + 1)}>+</button>;
}

function Mid({ onAdd }: { onAdd: (f: (n: number) => number) => void }) {
  const n = useContext(Ctx);
  if (n % 2 === 1) {
    return (
      <section>
        <Child onAdd={onAdd} />
      </section>
    );
  }
  return (
    <div>
      <Child onAdd={onAdd} />
    </div>
  );
}

export function App() {
  const [n, setN] = useState(0);
  return (
    <Ctx.Provider value={n}>
      <Mid onAdd={setN} />
    </Ctx.Provider>
  );
}
