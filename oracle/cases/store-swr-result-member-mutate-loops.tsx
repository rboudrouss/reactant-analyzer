// oracle: react=loop
// `mutate` read off the whole result, on `[res.data]`.
import { useEffect } from "react";
import useSWR from "swr";

const fetcher = (k: string) => Promise.resolve({ k });

export function App() {
  const res = useSWR("/k", fetcher);
  useEffect(() => {
    res.mutate({ on: Math.random() }, false);
  }, [res.data]);
  return <main>{String(res.data)}</main>;
}
