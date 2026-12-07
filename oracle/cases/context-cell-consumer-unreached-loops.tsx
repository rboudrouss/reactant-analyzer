// oracle: react=loop
// #28: the consumer is mounted only through a value the analysis does not
// resolve (an element type read off a table), so no parent analysis reaches
// it; it is analysed on its own, and its read of the cell still sees the
// provider's closure, which it calls after every render.
import { createContext, useContext, useEffect, useState } from "react";

const Ctx = createContext<{ bump: () => void }>({ bump: () => {} });

function Consumer() {
  const { bump } = useContext(Ctx);
  useEffect(() => {
    bump();
  });
  return null;
}

const views: Record<string, any> = { main: Consumer };

export function App({ view = "main" }: { view?: string }) {
  const [n, setN] = useState(0);
  const View = views[view];
  return (
    <Ctx.Provider value={{ bump: () => setN(n + 1) }}>
      <View />
      <p>{n}</p>
    </Ctx.Provider>
  );
}
