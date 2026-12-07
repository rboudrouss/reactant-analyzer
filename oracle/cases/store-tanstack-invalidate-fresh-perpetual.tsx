// oracle: react=perpetual
// The effect on `[data]` invalidates the query, whose function answers a new
// value each time: TanStack refetches and notifies from its own timers, so the
// program re-renders once per timer callback for ever.
import { useEffect } from "react";
import { QueryClient, QueryClientProvider, useQuery, useQueryClient } from "@tanstack/react-query";

function Page() {
  const client = useQueryClient();
  const { data } = useQuery({ queryKey: ["k"], queryFn: () => ({ r: Math.random() }) });
  useEffect(() => {
    client.invalidateQueries({ queryKey: ["k"] });
  }, [data]);
  return <main>{String(data)}</main>;
}

const client = new QueryClient();

export function App() {
  return (
    <QueryClientProvider client={client}>
      <Page />
    </QueryClientProvider>
  );
}
