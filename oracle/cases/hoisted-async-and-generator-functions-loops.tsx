// oracle: react=loop
// oracle: default=tp
// #529: `async function` and `function*` are bound from the start too.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    load().next();
  }, [n]);
  return <i>{n}</i>;
  async function* load() {
    setN(n + 1);
  }
}
