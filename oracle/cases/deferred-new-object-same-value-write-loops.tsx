// oracle: react=loop
import { useDeferredValue, useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useDeferredValue({ v: 0 });
  useEffect(() => {
    setN(1);
  });
  return <div>{n}</div>;
}
