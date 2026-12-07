// oracle: react=converges
// #423: the consumer's effect on the context value's member writes its own
// state and the provider's other slot, which the value does not hold:
// the provider re-renders and builds a new object, but `items` is the same
// state value, so the effect does not run again.
import { createContext, useContext, useEffect, useState } from "react";

const Ctx = createContext<any>({ items: [], mark: () => {} });

function Provider({ children }: { children: any }) {
  const [items] = useState([1, 2]);
  const [, setSeen] = useState(0);
  return <Ctx.Provider value={{ items, mark: () => setSeen((k) => k + 1) }}>{children}</Ctx.Provider>;
}

function Consumer() {
  const { items, mark } = useContext(Ctx);
  const [local, setLocal] = useState<number[]>([]);
  useEffect(() => {
    setLocal(items.map((x: number) => x * 2));
    mark();
  }, [items]);
  return <p>{local.length}</p>;
}

export function App() {
  return (
    <Provider>
      <Consumer />
    </Provider>
  );
}
