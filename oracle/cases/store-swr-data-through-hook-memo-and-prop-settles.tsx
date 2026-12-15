// oracle: react=converges
// The cached value through a custom hook that hands it back untouched, a memo
// over it with exact deps, and a child that syncs it from a prop: the same
// reference at each re-render the copies cause (#296).
import { useEffect, useMemo, useState } from "react";
import useSWR from "swr";

const fetcher = (k: string) => Promise.resolve([k, "b", "a"]);

function useItems() {
  const { data } = useSWR("/items", fetcher);
  return data;
}

function Child({ items }: { items: any }) {
  const [local, setLocal] = useState<any>(null);
  useEffect(() => {
    setLocal({ items });
  }, [items]);
  return <i>{String(local?.items?.length)}</i>;
}

export function App() {
  const items = useItems();
  const sorted = useMemo(() => (items ?? []).slice().sort(), [items]);
  const [first, setFirst] = useState<any>(null);
  useEffect(() => {
    setFirst({ v: sorted[0] });
  }, [sorted]);
  return (
    <main>
      {String(first?.v)}
      <Child items={items} />
    </main>
  );
}
