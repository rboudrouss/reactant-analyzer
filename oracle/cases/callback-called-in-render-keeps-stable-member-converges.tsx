// oracle: react=converges
// A `useCallback` literal nothing unseen holds is not run by it: what a call of
// it in the render returns is the object it builds.
import { useCallback, useEffect, useState } from "react";

const SHARED = { v: 1 };

export function App() {
  const [n, setN] = useState(0);
  const create = useCallback(() => ({ shared: SHARED }), []);
  const { shared } = create();
  useEffect(() => {
    setN((x) => x + 1);
  }, [shared]);
  return <div>{n}</div>;
}
