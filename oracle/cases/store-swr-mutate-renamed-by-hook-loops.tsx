// oracle: react=loop
// A custom hook hands SWR's `mutate` back under another name; the effect on the
// value writes a new one through it (#508: the writer is a value).
import { useEffect } from "react";
import useSWR from "swr";

function useThing() {
  const { data, mutate } = useSWR("/k", null);
  return { thing: data, update: mutate };
}

export function App() {
  const { thing, update } = useThing();
  useEffect(() => {
    update({ t: Math.random() }, false);
  }, [thing]);
  return <i>{String(thing?.t)}</i>;
}
