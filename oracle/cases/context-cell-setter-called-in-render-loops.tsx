// oracle: react=loop
// #28: the provider renders `children` and hands its setter in the value; the
// consumer, no element child of the provider, calls it while it renders. The
// provider's value is read only by the program, so the claim is the
// consumer's read, not a hand-over of the value.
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
  setN(Math.random());
  return null;
}

export function App() {
  return (
    <Provider>
      <Consumer />
    </Provider>
  );
}
