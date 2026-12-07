// oracle: react=converges
// `setQueryData` of a value equal to the cached one: structural sharing keeps
// `data`. A tolerated Warning.
import { useEffect } from "react";
import { QueryClient, QueryClientProvider, useQuery, useQueryClient } from "@tanstack/react-query";

function Page() {
  const client = useQueryClient();
  const { data } = useQuery({ queryKey: ["k"], queryFn: () => ({ on: 1 }) });
  useEffect(() => {
    client.setQueryData(["k"], { on: 1 });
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
