// oracle: react=loop
// The effect on `[data]` writes a new value into the key `data` reads, through
// the hook's bound `mutate`: SWR stores it and notifies the hook, `data` is the
// new value, and the effect runs again, for ever.
import { useEffect } from "react";
import useSWR from "swr";

const fetcher = (k: string) => Promise.resolve({ k });

export function App() {
  const { data, mutate } = useSWR("/k", fetcher);
  useEffect(() => {
    mutate({ on: Math.random() }, false);
  }, [data]);
  return <main>{String(data)}</main>;
}
