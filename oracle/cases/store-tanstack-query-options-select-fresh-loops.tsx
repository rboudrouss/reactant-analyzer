// oracle: react=loop
// The helper's options carry an inline `select` that builds a `Date`: `data` is
// new at each render, through the helper too (#296).
import { useEffect, useState } from "react";
import { QueryClient, QueryClientProvider, queryOptions, useQuery } from "@tanstack/react-query";

const itemOptions = (id: number) =>
  queryOptions({ queryKey: ["i", id], queryFn: () => id, select: (d: number) => new Date(d) });

function Page() {
  const { data } = useQuery(itemOptions(1));
  const [v, setV] = useState<any>(null);
  useEffect(() => {
    setV({ at: data });
  }, [data]);
  return <i>{String(v?.at)}</i>;
}

const client = new QueryClient();

export function App() {
  return (
    <QueryClientProvider client={client}>
      <Page />
    </QueryClientProvider>
  );
}
