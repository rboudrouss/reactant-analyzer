// oracle: react=converges
// `setQueryData` runs once, from a mount-only effect: the query moves once and
// nothing writes it again.
import { useEffect } from "react";
import { QueryClient, QueryClientProvider, useQuery, useQueryClient } from "@tanstack/react-query";

function Page() {
  const client = useQueryClient();
  const { data } = useQuery({ queryKey: ["k"], queryFn: () => 1 });
  useEffect(() => {
    client.setQueryData(["k"], { on: Math.random() });
  }, []);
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
