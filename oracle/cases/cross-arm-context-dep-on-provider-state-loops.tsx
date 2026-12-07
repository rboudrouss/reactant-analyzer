// oracle: react=loop
// #483's neighbour: as `cross-arm-context-provider-children-settles`, but
// the effect depends on the provider's state read from the context, which
// each registration replaces.
import { createContext, useContext, useEffect, useState } from "react";

type L = { id: string };

const Ctx = createContext<{ listeners: L[]; setListeners: (f: (p: L[]) => L[]) => void }>({
  listeners: [],
  setListeners: () => {},
});

function Provider({ children }: { children: any }) {
  const [listeners, setListeners] = useState<L[]>([]);
  return <Ctx.Provider value={{ listeners, setListeners }}>{children}</Ctx.Provider>;
}

function Consumer() {
  const { listeners, setListeners } = useContext(Ctx);
  useEffect(() => {
    setListeners((prev) => [...prev.filter((l) => l.id !== "k"), { id: "k" }]);
  }, [listeners]);
  return <p>{listeners.length}</p>;
}

export function App() {
  return (
    <Provider>
      <Consumer />
    </Provider>
  );
}
