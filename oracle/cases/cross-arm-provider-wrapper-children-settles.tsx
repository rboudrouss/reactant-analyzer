// oracle: react=converges
// #483: as `cross-arm-context-provider-children-settles`, the consumer
// passed through a component with no hook that renders its children in a
// fixed host element: nothing on its way up renders again on the
// provider's write, and its deps are its own state.
import { createContext, useContext, useEffect, useState } from "react";

const Ctx = createContext<(f: (n: number) => number) => void>(() => {});

function Provider({ children }: { children: any }) {
  const [, setN] = useState(0);
  return <Ctx.Provider value={setN}>{children}</Ctx.Provider>;
}

function Frame({ children }: { children: any }) {
  return <main>{children}</main>;
}

function Consumer() {
  const bump = useContext(Ctx);
  const [t, setT] = useState(0);
  useEffect(() => {
    bump((n) => n + 1);
  }, [t]);
  return <button onClick={() => setT(t + 1)}>+</button>;
}

export function App() {
  return (
    <Provider>
      <Frame>
        <Consumer />
      </Frame>
    </Provider>
  );
}
