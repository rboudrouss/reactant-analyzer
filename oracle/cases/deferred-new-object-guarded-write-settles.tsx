// oracle: react=converges
// oracle: default=tn
import { useDeferredValue, useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useDeferredValue({ v: 0 });
  useEffect(() => {
    if (n === 0) setN(1);
  });
  return <div>{n}</div>;
}
