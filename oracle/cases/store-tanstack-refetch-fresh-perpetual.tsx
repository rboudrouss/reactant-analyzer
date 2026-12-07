// oracle: react=perpetual
// The effect on `[data]` refetches a query that answers a new value each time.
import { useEffect } from "react";
import { QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";

function Page() {
  const { data, refetch } = useQuery({ queryKey: ["k"], queryFn: () => ({ r: Math.random() }) });
  useEffect(() => {
    refetch();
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
