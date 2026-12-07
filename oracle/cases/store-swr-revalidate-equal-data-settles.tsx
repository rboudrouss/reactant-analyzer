// oracle: react=converges
// The effect on `[data]` revalidates the key; the fetcher answers a value equal
// to the cached one, which SWR's `compare` keeps, so `data` does not move. The
// analyzer cannot tell the answer is equal: a tolerated Warning.
import { useEffect } from "react";
import useSWR from "swr";

const fetcher = (k: string) => Promise.resolve({ k });

export function App() {
  const { data, mutate } = useSWR("/k", fetcher);
  useEffect(() => {
    mutate();
  }, [data]);
  return <main>{String(data)}</main>;
}
