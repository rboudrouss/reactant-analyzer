// oracle: react=converges
// #423 (W6 c1): an effect on a context value's member stores a fresh array.
// The consumer's own re-render does not re-render the provider, so the
// member is the same reference and the effect does not run again.
import { createContext, useContext, useEffect, useState } from "react";

const Ctx = createContext({ items: [] as number[] });

function Provider({ children }: { children: any }) {
  const [items] = useState([1, 2]);
  return <Ctx.Provider value={{ items }}>{children}</Ctx.Provider>;
}

function Consumer() {
  const { items } = useContext(Ctx);
  const [local, setLocal] = useState<number[]>([]);
  useEffect(() => {
    setLocal(items.map((x) => x * 2));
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
