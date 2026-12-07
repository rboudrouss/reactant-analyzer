// oracle: react=converges
// A mount-only effect writes the cache once, and nothing remounts the component.
import { useEffect } from "react";
import useSWR from "swr";

const fetcher = (k: string) => Promise.resolve({ k });

export function App() {
  const { data, mutate } = useSWR("/k", fetcher);
  useEffect(() => {
    mutate({ on: Math.random() }, false);
  }, []);
  return <main>{String(data)}</main>;
}
