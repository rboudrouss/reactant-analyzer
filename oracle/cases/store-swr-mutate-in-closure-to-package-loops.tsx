// oracle: react=loop
// A closure calling the writer, handed to a package's function that runs it at
// once (`ext.runNow`): the hand-over, at the setter's level (#508).
import { useEffect } from "react";
import useSWR from "swr";
import { runNow } from "ext";

export function App() {
  const { data, mutate } = useSWR("/k", null);
  useEffect(() => {
    runNow(() => mutate({ t: Math.random() }, false));
  }, [data]);
  return <i>{String(data?.t)}</i>;
}
