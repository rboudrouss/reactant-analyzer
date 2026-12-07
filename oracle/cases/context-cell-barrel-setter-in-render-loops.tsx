// @file App.tsx
// oracle: react=loop
// #28, #30: the context is declared in one file and reached by the provider
// and the consumer through a barrel that re-exports it. The barrel names the
// same cell: the consumer calls the provider's setter while it renders.
import { useState } from "react";
import { Ctx } from "./barrel";
import { Consumer } from "./consumer";

function Provider({ children }: { children: any }) {
  const [n, setN] = useState(0);
  return (
    <Ctx.Provider value={{ setN }}>
      <p>{n}</p>
      {children}
    </Ctx.Provider>
  );
}

export function App() {
  return (
    <Provider>
      <Consumer />
    </Provider>
  );
}

// @file ctx.tsx
import { createContext } from "react";
export const Ctx = createContext<{ setN: (n: number) => void }>({ setN: () => {} });

// @file barrel.tsx
export { Ctx } from "./ctx";

// @file consumer.tsx
import { useContext } from "react";
import { Ctx } from "./barrel";

export function Consumer() {
  const { setN } = useContext(Ctx);
  setN(Math.random());
  return null;
}
