// oracle: react=loop
// `Reflect.set` writes the option no member write spells (#296).
import { useEffect, useState } from "react";
import useSWR from "swr";

let count = 0;
const fresh = () => ({ t: ++count });

export function App() {
  const [n, setN] = useState(0);
  const options: any = {};
  Reflect.set(options, "fallbackData", fresh());
  const { data } = useSWR("/k", null, options);
  useEffect(() => {
    setN((x) => x + 1);
  }, [data]);
  return <i>{n}</i>;
}
