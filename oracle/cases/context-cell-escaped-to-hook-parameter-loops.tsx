// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #28: the context object is handed to a function as a value (a hook that
// reads whatever context it is given): not a use of React's API alone, so
// the context is not read through a cell and the provider's value keeps
// today's reading — handed over. The consumer calls the setter after every
// render: a loop.
import { createContext, useContext, useEffect, useState } from "react";

const Ctx = createContext<{ bump: () => void }>({ bump: () => {} });

function useFrom(c: any) {
  return useContext(c) as { bump: () => void };
}

function Consumer() {
  const { bump } = useFrom(Ctx);
  useEffect(() => {
    bump();
  });
  return null;
}

export function App() {
  const [n, setN] = useState(0);
  return (
    <Ctx.Provider value={{ bump: () => setN(n + 1) }}>
      <Consumer />
      <p>{n}</p>
    </Ctx.Provider>
  );
}
