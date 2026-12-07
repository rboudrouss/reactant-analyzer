// oracle: react=loop
// #28: React 19's provider form, `<Ctx value={…}>`: the context object
// itself is the element type. The consumer calls the provider's closure
// after every render.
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
    <Ctx value={{ bump: () => setN(n + 1) }}>
      <Consumer />
      <p>{n}</p>
    </Ctx>
  );
}
