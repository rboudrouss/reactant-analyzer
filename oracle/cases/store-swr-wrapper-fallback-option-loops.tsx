// oracle: react=loop
// The same wrapper called with a fresh `fallbackData` and no fetcher: the cache
// stays empty, `data` is that fallback, new at each render (#296).
import { useEffect, useState } from "react";
import useSWR from "swr";

function useWorkspace({ swrOpts }: { swrOpts?: any } = {}) {
  const { data: workspace } = useSWR("/api/w", null, { dedupingInterval: 60000, ...swrOpts });
  return { workspace };
}

export function App() {
  const { workspace } = useWorkspace({ swrOpts: { fallbackData: { id: "w" } } });
  const [v, setV] = useState<any>(null);
  useEffect(() => {
    setV({ w: workspace });
  }, [workspace]);
  return <i>{String(v?.w?.id)}</i>;
}
