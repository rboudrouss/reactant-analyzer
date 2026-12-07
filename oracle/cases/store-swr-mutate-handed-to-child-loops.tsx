// oracle: react=loop
// `mutate` handed to a child as a value: the child's effect on `data` writes a
// new value through it (and counts in its own state), which moves `data`.
import { useEffect, useState } from "react";
import useSWR from "swr";

function Child({ data, save }: any) {
  const [, setSeen] = useState(0);
  useEffect(() => {
    setSeen((c: number) => c + 1);
    save({ ...data, t: Math.random() }, false);
  }, [data]);
  return <i>{String(data?.t)}</i>;
}

export function App() {
  const { data, mutate } = useSWR("/k", null);
  return <Child data={data} save={mutate} />;
}
