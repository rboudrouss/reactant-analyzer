// oracle: react=loop
// #423 (W6 c1m): the provider is the consumer's element parent and the
// consumer writes the provider's state with a fresh value through a setter
// prop; the context value is rebuilt at each provider render.
import { createContext, useContext, useEffect, useState } from "react";

const Ctx = createContext({ items: [] as number[] });

function Consumer({ onSync }: { onSync: (v: number[]) => void }) {
  const { items } = useContext(Ctx);
  useEffect(() => {
    onSync(items.map((x) => x * 2));
  }, [items]);
  return <p>{items.length}</p>;
}

export function App() {
  const [items, setItems] = useState<number[]>([1]);
  return (
    <Ctx.Provider value={{ items }}>
      <Consumer onSync={setItems} />
    </Ctx.Provider>
  );
}
