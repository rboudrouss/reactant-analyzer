// oracle: react=converges
// #28: the neighbour of `context-cell-setter-called-in-render-loops`: the
// consumer calls the provider's setter only from a click. React calls
// nothing of a provider's value, so nothing runs it while rendering.
import { createContext, useContext, useState } from "react";

const Ctx = createContext<{ setN: (n: number) => void }>({ setN: () => {} });

function Provider({ children }: { children: any }) {
  const [n, setN] = useState(0);
  return (
    <Ctx.Provider value={{ setN }}>
      <p>{n}</p>
      {children}
    </Ctx.Provider>
  );
}

function Consumer() {
  const { setN } = useContext(Ctx);
  return <button onClick={() => setN(Math.random())}>go</button>;
}

export function App() {
  return (
    <Provider>
      <Consumer />
    </Provider>
  );
}
