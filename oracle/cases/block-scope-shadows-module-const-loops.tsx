// oracle: react=loop
// oracle: default=tp
// #521: a block constant named like a module constant is not it; after the
// block `LIMIT` is the module's again.
import { useEffect, useState } from "react";

const LIMIT: any = 1;

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    {
      const LIMIT = 5;
      void LIMIT;
    }
    if (LIMIT === 1) setN((k) => k + 1);
  });
  return <i>{n}</i>;
}
