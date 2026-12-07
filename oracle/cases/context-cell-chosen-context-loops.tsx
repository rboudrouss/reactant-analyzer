// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #28: the context a consumer reads is chosen at run time
// (`const C = cond ? A : B`): both are read as values, so neither is read
// through a cell; the providers' values keep today's reading.
import { createContext, useContext, useEffect, useState } from "react";

const A = createContext<{ bump: () => void }>({ bump: () => {} });
const B = createContext<{ bump: () => void }>({ bump: () => {} });

function Consumer({ first }: { first: boolean }) {
  const C = first ? A : B;
  const { bump } = useContext(C);
  useEffect(() => {
    bump();
  });
  return null;
}

export function App() {
  const [n, setN] = useState(0);
  return (
    <A.Provider value={{ bump: () => setN(n + 1) }}>
      <B.Provider value={{ bump: () => {} }}>
        <Consumer first={true} />
      </B.Provider>
      <p>{n}</p>
    </A.Provider>
  );
}
