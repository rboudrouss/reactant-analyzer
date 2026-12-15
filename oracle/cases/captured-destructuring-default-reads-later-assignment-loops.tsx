// oracle: react=loop
// #531: a variable a destructuring default declared is one the callback
// holds like any other.
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let { go = false }: any = {};
    Promise.resolve().then(() => { if (go) setN((c) => c + 1); });
    go = true;
  });
  return <div>{n}</div>;
}
