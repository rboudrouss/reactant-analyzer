// oracle: react=loop
// #483's neighbour: the consumer's deps are its own state, but the page
// above it reads the provider's context and wraps the consumer in another
// element when the provider's state changes: each write remounts the
// consumer, whose effect runs again on mount.
import { createContext, useContext, useEffect, useState } from "react";

const Ctx = createContext<{ n: number; bump: (f: (n: number) => number) => void }>({
  n: 0,
  bump: () => {},
});

function Provider({ children }: { children: any }) {
  const [n, setN] = useState(0);
  return <Ctx.Provider value={{ n, bump: setN }}>{children}</Ctx.Provider>;
}

function Consumer() {
  const { bump } = useContext(Ctx);
  const [t, setT] = useState(0);
  useEffect(() => {
    bump((n) => n + 1);
  }, [t]);
  return <button onClick={() => setT(t + 1)}>+</button>;
}

function Page() {
  const { n } = useContext(Ctx);
  if (n % 2 === 1) {
    return (
      <section>
        <Consumer />
      </section>
    );
  }
  return (
    <div>
      <Consumer />
    </div>
  );
}

export function App() {
  return (
    <Provider>
      <Page />
    </Provider>
  );
}
