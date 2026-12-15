// oracle: react=loop
import { useDeferredValue, useEffect, useState } from "react";
function Child({ shown, set }: any) {
  useEffect(() => {
    set(1);
  }, [shown]);
  return null;
}
export function App() {
  const [n, setN] = useState(0);
  const shown = useDeferredValue({ n });
  return <Child shown={shown} set={setN} />;
}
