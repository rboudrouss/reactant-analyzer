// oracle: react=converges
// The write falsifies its own guard: once `data` is set the effect writes no
// more. A store write is never killed, so the analyzer keeps a tolerated
// Warning.
import { useEffect } from "react";
import useSWR from "swr";

export function App() {
  const { data, mutate } = useSWR("/k", null);
  useEffect(() => {
    if (!data) mutate({ on: Math.random() }, false);
  }, [data]);
  return <main>{String(data)}</main>;
}
