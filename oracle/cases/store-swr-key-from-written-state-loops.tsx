// oracle: react=loop
// The key moves with the state the effect writes: each write asks a new key,
// whose answer is a new `data`, which writes the state again.
import { useEffect, useState } from "react";
import useSWR from "swr";

const fetcher = (k: string) => Promise.resolve({ next: k.length + Math.random() });

export function App() {
  const [n, setN] = useState(0);
  const { data } = useSWR(`/k/${n}`, fetcher);
  useEffect(() => {
    if (data) setN(data.next);
  }, [data]);
  return <i>{n}</i>;
}
