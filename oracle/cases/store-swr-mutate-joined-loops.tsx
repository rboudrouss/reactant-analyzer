// oracle: react=loop
// A writer joined with a function that writes nothing: the value may be either,
// and here it is the writer (#508).
import { useEffect } from "react";
import useSWR from "swr";

const noop = (..._args: any[]) => {};

export function App() {
  const { data, mutate } = useSWR("/k", null);
  const f = Math.random() > 2 ? noop : mutate;
  useEffect(() => {
    f({ t: Math.random() }, false);
  }, [data]);
  return <i>{String(data?.t)}</i>;
}
