// oracle: react=loop
// SWR's `mutate` stored in a ref and called through `ref.current(…)` from the
// effect on the value it writes (#508).
import { useEffect, useRef } from "react";
import useSWR from "swr";

export function App() {
  const { data, mutate } = useSWR("/k", null);
  const ref = useRef<any>(null);
  ref.current = mutate;
  useEffect(() => {
    ref.current({ t: Math.random() }, false);
  }, [data]);
  return <i>{String(data?.t)}</i>;
}
