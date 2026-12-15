// oracle: react=loop
// `useDeferredValue` of an object made by the render hands a new one to the effect after every deferred render (#496).
import { useDeferredValue, useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  const d = useDeferredValue({ n: 1 });
  useEffect(() => { setN((c) => c + 1); }, [d]);
  return <i>{n}</i>;
}
