// oracle: react=loop
// The package's own `mutate` export writes the key the hook reads.
import { useEffect } from "react";
import useSWR, { mutate } from "swr";

const fetcher = (k: string) => Promise.resolve({ k });

export function App() {
  const { data } = useSWR("/k", fetcher);
  useEffect(() => {
    mutate("/k", { on: Math.random() }, false);
  }, [data]);
  return <main>{String(data)}</main>;
}
