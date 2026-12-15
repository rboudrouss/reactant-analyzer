// oracle: react=converges
// #496: the deferred value changes only when the value it defers does.
import { useDeferredValue, useEffect, useState } from "react";

export function App() {
  const [query] = useState("a");
  const deferred = useDeferredValue(query);
  const [length, setLength] = useState(0);
  useEffect(() => {
    setLength(deferred.length);
  }, [deferred]);
  return <i>{length}</i>;
}
