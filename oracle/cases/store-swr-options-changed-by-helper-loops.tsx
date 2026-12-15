// oracle: react=loop
// A helper gives the options object a `fallbackData` its literal does not name,
// new at every render, so `data` is new at every render too (#296).
import { useEffect, useState } from "react";
import useSWR from "swr";

let count = 0;
const fresh = () => ({ t: ++count });

function addFallback(o: any) {
  o.fallbackData = fresh();
}

export function App() {
  const [n, setN] = useState(0);
  const options: any = {};
  addFallback(options);
  const { data } = useSWR("/k", null, options);
  useEffect(() => {
    setN((x) => x + 1);
  }, [data]);
  return <i>{n}</i>;
}
