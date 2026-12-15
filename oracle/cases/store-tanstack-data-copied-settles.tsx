// oracle: react=converges
// The effect copies a query's `data` into state: the result object is new at
// each render, but its `data` is the query state's, which nothing writes here
// (#296). A mutation's `data` too.
import { useEffect, useState } from "react";
import { QueryClient, QueryClientProvider, useMutation, useQuery } from "@tanstack/react-query";

function Page() {
  const { data: groups } = useQuery({ queryKey: ["g"], queryFn: () => [{ on: true }, { on: false }] });
  const m = useMutation({ mutationFn: (x: number) => Promise.resolve(x + 1) });
  const [sel, setSel] = useState<any[]>([]);
  const [last, setLast] = useState<any>(null);
  useEffect(() => {
    if (groups) setSel(groups.filter((g: any) => g.on));
  }, [groups]);
  useEffect(() => {
    setLast({ d: m.data });
  }, [m.data]);
  return <button onClick={() => m.mutate(1)}>{sel.length}{String(last?.d)}</button>;
}

const client = new QueryClient();

export function App() {
  return (
    <QueryClientProvider client={client}>
      <Page />
    </QueryClientProvider>
  );
}
