// oracle: react=loop
// A `use` middleware wraps the hook and hands back a new `data` at each render.
import { useEffect, useState } from "react";
import useSWR from "swr";

const fresh = (next: any) => (k: any, f: any, c: any) => ({ ...next(k, f, c), data: {} });

export function App() {
  const { data } = useSWR("/k", null, { use: [fresh] });
  const [v, setV] = useState<any>(null);
  useEffect(() => {
    setV({ d: data });
  }, [data]);
  return <i>{String(v)}</i>;
}
