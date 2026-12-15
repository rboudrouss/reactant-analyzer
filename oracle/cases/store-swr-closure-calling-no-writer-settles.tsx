// oracle: react=converges
// A parent's closure a child's effect runs on the cached value calls no writer:
// nothing writes the store, the value holds (#508, #296).
import { useEffect } from "react";
import useSWR from "swr";
import { format } from "ext";

function Child({ data, onDone }: any) {
  useEffect(() => {
    onDone();
  }, [data]);
  return null;
}

export function App() {
  const { data } = useSWR("/k", null);
  return <Child data={data} onDone={() => format(1)} />;
}
