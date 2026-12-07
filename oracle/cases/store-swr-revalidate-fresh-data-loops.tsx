// oracle: react=loop
// The effect on `[data]` revalidates the key, and the fetcher answers a new
// value each time: `data` moves, the effect revalidates again, for ever.
import { useEffect } from "react";
import useSWR from "swr";

const fetcher = (k: string) => Promise.resolve({ k, r: Math.random() });

export function App() {
  const { data, mutate } = useSWR("/k", fetcher);
  useEffect(() => {
    mutate();
  }, [data]);
  return <main>{String(data)}</main>;
}
