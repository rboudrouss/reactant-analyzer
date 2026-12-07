// oracle: react=loop
// #28: two providers of one context, one with a no-op, one with a closure
// that steps its owner's state. The consumer under the second calls it after
// every render: each step re-renders its provider, and the consumer under
// it. The cell joins both values; the one that loops must stay claimed.
import { createContext, useContext, useEffect, useState } from "react";

const Ctx = createContext<{ bump: () => void }>({ bump: () => {} });

function Consumer() {
  const { bump } = useContext(Ctx);
  useEffect(() => {
    bump();
  });
  return null;
}

function Counter() {
  const [n, setN] = useState(0);
  return (
    <Ctx.Provider value={{ bump: () => setN(n + 1) }}>
      <Consumer />
      <p>{n}</p>
    </Ctx.Provider>
  );
}

export function App() {
  return (
    <div>
      <Ctx.Provider value={{ bump: () => {} }}>
        <Consumer />
      </Ctx.Provider>
      <Counter />
    </div>
  );
}
