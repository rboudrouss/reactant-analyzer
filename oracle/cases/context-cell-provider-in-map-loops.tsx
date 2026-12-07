// oracle: react=loop
// #28, #30: a provider written in a `map` callback. Its value's closure steps
// the owner's state, which the consumer calls after every render.
import { createContext, useContext, useEffect, useState } from "react";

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
  return (
    <div>
      {[1].map((k) => (
        <Ctx.Provider key={k} value={{ bump: () => setN(n + 1) }}>
          <Consumer />
        </Ctx.Provider>
      ))}
      <p>{n}</p>
    </div>
  );
}
