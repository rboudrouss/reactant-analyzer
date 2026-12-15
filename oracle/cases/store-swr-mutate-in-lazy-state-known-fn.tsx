// oracle: react=loop
// oracle: known=fn #519
// #519 for a store writer, a setter of the store slot (#508): SWR's `mutate`
// returned by a lazy state initializer and called through the slot.
import { useEffect, useState } from "react";
import useSWR from "swr";

export function App() {
  const { data, mutate } = useSWR("/k", null);
  const [save] = useState(() => mutate);
  useEffect(() => {
    save({ t: Math.random() }, false);
  }, [data]);
  return <i>{String(data?.t)}</i>;
}
