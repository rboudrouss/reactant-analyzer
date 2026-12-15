// oracle: react=loop
// The options object is written under another of its names (#296).
import { useEffect, useState } from "react";
import useSWR from "swr";

let count = 0;
const fresh = () => ({ t: ++count });

export function App() {
  const [n, setN] = useState(0);
  const options: any = {};
  const same = options;
  same.fallbackData = fresh();
  const { data } = useSWR("/k", null, options);
  useEffect(() => {
    setN((x) => x + 1);
  }, [data]);
  return <i>{n}</i>;
}
