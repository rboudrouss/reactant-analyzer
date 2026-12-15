// oracle: react=converges
// The options come from a program helper that returns `queryOptions({...})`,
// TanStack's identity helper: no option recomputes `data`, and the copy
// settles (#296).
import { useEffect, useState } from "react";
import { QueryClient, QueryClientProvider, queryOptions, useQuery } from "@tanstack/react-query";

const itemOptions = (id: number) =>
  queryOptions({ queryKey: ["i", id], queryFn: () => ({ name: "a" + id }) });

function Page() {
  const { data } = useQuery(itemOptions(1));
  const [v, setV] = useState<any>(null);
  useEffect(() => {
    setV({ name: data?.name ?? null });
  }, [data]);
  return <i>{String(v?.name)}</i>;
}

const client = new QueryClient();

export function App() {
  return (
    <QueryClientProvider client={client}>
      <Page />
    </QueryClientProvider>
  );
}
