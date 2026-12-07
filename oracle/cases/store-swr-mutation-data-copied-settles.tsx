// oracle: react=converges
// `useSWRMutation`'s `data` is the hook's own state, which only `trigger` and
// `reset` move; neither runs here, so the copy settles (#296).
import { useEffect, useState } from "react";
import useSWRMutation from "swr/mutation";

const fetcher = (k: string) => Promise.resolve({ k });

export function App() {
  const { data, trigger } = useSWRMutation("/k", fetcher);
  const [v, setV] = useState<any>(null);
  useEffect(() => {
    setV({ d: data });
  }, [data]);
  return <button onClick={() => trigger()}>{String(v?.d)}</button>;
}
