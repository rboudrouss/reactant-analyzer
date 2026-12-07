// oracle: react=loop
// #483's neighbour: the provider does not build the consumer's element, it
// renders `children` under a key its state sets. Each write remounts the
// consumer, whose effect runs again on mount whatever its deps.
import { createContext, useContext, useEffect, useState } from "react";

const Ctx = createContext<(f: (n: number) => number) => void>(() => {});

function Provider({ children }: { children: any }) {
  const [s, setS] = useState(0);
  return (
    <Ctx.Provider value={setS}>
      <div key={s}>{children}</div>
    </Ctx.Provider>
  );
}

function Consumer() {
  const bump = useContext(Ctx);
  const [t, setT] = useState(0);
  useEffect(() => {
    bump((n) => n + 1);
  }, [t]);
  return <button onClick={() => setT(t + 1)}>+</button>;
}

export function App() {
  return (
    <Provider>
      <Consumer />
    </Provider>
  );
}
