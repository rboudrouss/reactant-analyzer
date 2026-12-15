// oracle: react=loop
import { useDeferredValue, useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  const shown = useDeferredValue([1, 2].filter((x) => x > 1));
  useEffect(() => {
    setN(shown.length);
  }, [shown]);
  return <div>{n}</div>;
}
