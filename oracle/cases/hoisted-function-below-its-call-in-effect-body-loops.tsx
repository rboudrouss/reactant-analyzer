// oracle: react=loop
// oracle: default=tp
// #529: inside the effect's body too.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    g();
    function g() {
      setN((c) => c + 1);
    }
  });
  return <i>{n}</i>;
}
