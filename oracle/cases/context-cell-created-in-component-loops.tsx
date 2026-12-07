// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #28: a context `createContext` makes inside a component (once, through a
// ref) is no module binding: not covered, read as before. The consumer it is
// handed to calls the provider's closure after every render.
import { createContext, useContext, useEffect, useRef, useState } from "react";

function Consumer({ ctx }: { ctx: any }) {
  const { bump } = useContext(ctx) as { bump: () => void };
  useEffect(() => {
    bump();
  });
  return null;
}

export function App() {
  const [n, setN] = useState(0);
  const ref = useRef<any>(null);
  if (ref.current === null) ref.current = createContext({ bump: () => {} });
  const Ctx = ref.current;
  return (
    <Ctx.Provider value={{ bump: () => setN(n + 1) }}>
      <Consumer ctx={Ctx} />
      <p>{n}</p>
    </Ctx.Provider>
  );
}
