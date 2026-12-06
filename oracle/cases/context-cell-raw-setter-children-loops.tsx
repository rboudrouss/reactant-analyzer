// oracle: react=loop
// #423 (W6 c1s): the provider (no element ancestor of the consumer: it
// renders `children`) hands its raw setter in the value; the consumer's
// effect on `[items]` calls it, the provider re-renders with a new `items`.
import { createContext, useContext, useEffect, useState } from "react";

const Ctx = createContext<any>({ items: [], setN: () => {} });

function Provider({ children }: { children: any }) {
  const [n, setN] = useState(0);
  return <Ctx.Provider value={{ items: [n], setN }}>{children}</Ctx.Provider>;
}

function Consumer() {
  const { items, setN } = useContext(Ctx);
  const [, setLocal] = useState(0);
  useEffect(() => {
    setLocal(items.length);
    setN((k: number) => k + 1);
  }, [items]);
  return <p>{items.length}</p>;
}

export function App() {
  return (
    <Provider>
      <Consumer />
    </Provider>
  );
}
