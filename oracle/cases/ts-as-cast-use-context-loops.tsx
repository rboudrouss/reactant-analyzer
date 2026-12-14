// oracle: react=loop
// oracle: default=tp
// #520: `(useContext as any)(Ctx)` reads the context: the child's effect calls the
// parent's setter on every new value.
import { createContext, useContext, useEffect, useState } from "react";

const Ctx = createContext<any>(null);

function Child() {
  const v = (useContext as any)(Ctx);
  useEffect(() => {
    v.inc();
  }, [v]);
  return null;
}

export function App() {
  const [n, setN] = useState(0);
  return (
    <Ctx.Provider value={{ n, inc: () => setN((c) => c + 1) }}>
      <i>{n}</i>
      <Child />
    </Ctx.Provider>
  );
}
