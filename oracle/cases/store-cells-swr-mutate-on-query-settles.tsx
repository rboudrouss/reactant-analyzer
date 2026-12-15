// oracle: react=converges
// oracle: default=tn
// #539: the effect on a TanStack query's data revalidates SWR's cache, and
// nothing SWR runs writes the client: the query's data holds, the effect runs
// once. SWR's cache and TanStack's client are two cells of the store.
import { useEffect } from "react";
import useSWR from "swr";
import { QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";

let c = 0;
const fetcher = (k: string) => Promise.resolve({ k, r: ++c });
const client = new QueryClient();

function Panel() {
  const { data } = useQuery({ queryKey: ["q"], queryFn: () => ({ r: 1 }) });
  const { mutate } = useSWR("/k", fetcher);
  useEffect(() => {
    mutate();
  }, [data]);
  return <i>{String(data?.r)}</i>;
}

export function App() {
  return (
    <QueryClientProvider client={client}>
      <Panel />
    </QueryClientProvider>
  );
}
