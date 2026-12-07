// oracle: react=loop
// #28, #30: a provider element built in a `useMemo` recomputed on the state
// its value's closure steps: each step builds a new element, the consumer
// re-renders and its effect steps again.
import { createContext, useContext, useEffect, useMemo, useState } from "react";

const Ctx = createContext<{ bump: () => void }>({ bump: () => {} });

function Consumer() {
  const { bump } = useContext(Ctx);
  useEffect(() => {
    bump();
  });
  return null;
}

export function App() {
  const [n, setN] = useState(0);
  const tree = useMemo(
    () => (
      <Ctx.Provider value={{ bump: () => setN(n + 1) }}>
        <Consumer />
      </Ctx.Provider>
    ),
    [n],
  );
  return (
    <div>
      {tree}
      <p>{n}</p>
    </div>
  );
}
