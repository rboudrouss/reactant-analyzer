// oracle: react=loop
// `cfg["mutate"]`: a member read with a literal key is that member (#508).
import { useEffect } from "react";
import useSWR, { useSWRConfig } from "swr";

export function App() {
  const { data } = useSWR("/k", null);
  const cfg = useSWRConfig();
  useEffect(() => {
    cfg["mutate"]("/k", { t: Math.random() }, false);
  }, [data]);
  return <i>{String(data?.t)}</i>;
}
