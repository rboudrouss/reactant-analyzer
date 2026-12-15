// oracle: react=loop
// oracle: known=fn #519
// #519: a setter a lazy state initializer returns, called through the slot,
// writes nothing in the analysis; the effect bumps `n` for ever.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const [save] = useState(() => setN);
  useEffect(() => {
    save(n + 1);
  }, [n]);
  return <i>{n}</i>;
}
