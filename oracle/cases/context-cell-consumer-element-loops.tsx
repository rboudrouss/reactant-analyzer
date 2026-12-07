// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #28: `<Ctx.Consumer>` calls its function child with the value while it
// renders: a use the cell does not model, so the context keeps today's
// reading. The child calls the provider's setter while rendering.
import { createContext, useState } from "react";

const Ctx = createContext<{ setN: (n: number) => void }>({ setN: () => {} });

export function App() {
  const [n, setN] = useState(0);
  return (
    <Ctx.Provider value={{ setN }}>
      <p>{n}</p>
      <Ctx.Consumer>
        {(v) => {
          v.setN(Math.random());
          return null;
        }}
      </Ctx.Consumer>
    </Ctx.Provider>
  );
}
