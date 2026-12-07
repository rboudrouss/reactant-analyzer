// oracle: react=converges
// The effect copies the cached value into state: SWR hands back the same `data`
// until its cache is written, and nothing writes it here, so the copy's
// re-render does not run the effect again (#296).
import { useEffect, useState } from "react";
import useSWR from "swr";

const fetcher = (k: string) => Promise.resolve({ date: k });

export function App() {
  const { data } = useSWR("/k", fetcher);
  const [selected, setSelected] = useState<any>(null);
  useEffect(() => {
    setSelected({ at: data?.date ?? null });
  }, [data]);
  return <i>{String(selected?.at)}</i>;
}
