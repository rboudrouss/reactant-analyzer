// oracle: react=loop
// With the cache empty, SWR's `data` is the `fallbackData` option, a new object
// at each render: the copy re-renders, `data` is new, the effect runs again.
import { useEffect, useState } from "react";
import useSWR from "swr";

export function App() {
  const { data } = useSWR("/k", null, { fallbackData: {} });
  const [v, setV] = useState<any>(null);
  useEffect(() => {
    setV({ d: data });
  }, [data]);
  return <i>{String(v)}</i>;
}
