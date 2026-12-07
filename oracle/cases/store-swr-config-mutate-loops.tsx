// oracle: react=loop
// `useSWRConfig().mutate` writes the key the hook reads, a new value each time.
import { useEffect } from "react";
import useSWR, { useSWRConfig } from "swr";

const fetcher = (k: string) => Promise.resolve({ k });

export function App() {
  const { data } = useSWR("/k", fetcher);
  const { mutate } = useSWRConfig();
  useEffect(() => {
    mutate("/k", { on: Math.random() }, false);
  }, [data]);
  return <main>{String(data)}</main>;
}
