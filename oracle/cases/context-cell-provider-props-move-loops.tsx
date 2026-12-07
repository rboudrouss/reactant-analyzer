// oracle: react=loop
// #423: the provider has no state of its own; its value is new when its
// parent re-renders it with another prop. The consumer's effect on the
// value's member steps the parent's state: the provider's props move, its
// value is new, the effect runs again. The context moves with the provider's
// props node as well as with its slots.
import { createContext, useContext, useEffect, useState } from "react";

const Ctx = createContext({ items: [] as number[] });

function Provider({ n, children }: { n: number; children: any }) {
  return <Ctx.Provider value={{ items: [n] }}>{children}</Ctx.Provider>;
}

function Consumer({ onBump }: { onBump: () => void }) {
  const { items } = useContext(Ctx);
  useEffect(() => {
    onBump();
  }, [items]);
  return <p>{items.length}</p>;
}

export function App() {
  const [n, setN] = useState(0);
  return (
    <Provider n={n}>
      <Consumer onBump={() => setN((k) => k + 1)} />
    </Provider>
  );
}
