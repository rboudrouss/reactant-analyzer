// oracle: react=converges
// A wrapper hook with a destructured, defaulted parameter spread into the
// options, called with no argument: the default carries no option, `data`
// holds, and members read off the rebuilt object hold with it (#296).
import { useEffect, useState } from "react";
import useSWR from "swr";

const fetcher = (k: string) => Promise.resolve({ id: k, plan: "pro" });

function useWorkspace({ swrOpts }: { swrOpts?: any } = {}) {
  const { data: workspace, error } = useSWR("/api/w", fetcher, { dedupingInterval: 60000, ...swrOpts });
  return { ...workspace, id: workspace?.id, error };
}

export function App() {
  const { id } = useWorkspace();
  const [v, setV] = useState<any>(null);
  useEffect(() => {
    setV({ id });
  }, [id]);
  return <i>{String(v?.id)}</i>;
}
