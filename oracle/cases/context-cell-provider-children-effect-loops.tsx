// oracle: react=loop
// #423 (W6 c1n): the provider is no element ancestor of the consumer (it
// renders `children`), and the consumer's effect bumps the provider's state
// through the context. Each bump renders the provider, whose value holds a
// new `items` array, so the effect runs again. Once the provider's value is
// read only by the program (#28), the consumer's read claims it.
import { createContext, useContext, useEffect, useState } from "react";

const Ctx = createContext<any>({ items: [], bump: () => {} });

function Provider({ children }: { children: any }) {
  const [n, setN] = useState(0);
  return <Ctx.Provider value={{ items: [n], bump: () => setN((k) => k + 1) }}>{children}</Ctx.Provider>;
}

function Consumer() {
  const { items, bump } = useContext(Ctx);
  useEffect(() => {
    bump();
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
