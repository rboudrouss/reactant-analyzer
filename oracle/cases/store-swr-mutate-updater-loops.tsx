// oracle: react=loop
// The bound `mutate` flips `on` through an updater, with no revalidation: each
// write moves `data`, which runs the effect again.
import { useEffect } from "react";
import useSWR from "swr";

export function App() {
  const { data, mutate } = useSWR("/k", null);
  useEffect(() => {
    mutate((d: any) => ({ on: !d?.on }), { revalidate: false });
  }, [data]);
  return <main>{String(data)}</main>;
}
