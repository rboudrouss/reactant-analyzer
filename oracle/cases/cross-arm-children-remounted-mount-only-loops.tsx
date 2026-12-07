// oracle: react=loop
// oracle: known=fn #489
// As `cross-arm-children-remounted-by-key-loops`, with a mount-only effect:
// the provider renders `children` under a key its state sets, so each write
// remounts the consumer, whose `[]` effect runs again on mount. The
// component tree reads the consumer as mounted by `App` alone, which holds
// still.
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
  useEffect(() => {
    bump((n) => n + 1);
  }, []);
  return null;
}

export function App() {
  return (
    <Provider>
      <Consumer />
    </Provider>
  );
}
