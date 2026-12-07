// oracle: react=converges
// The effect on `[data]` invalidates the query, whose function answers an equal
// value: structural sharing keeps `data`, and the effect does not run again.
// The analyzer cannot tell the answer is equal: a tolerated Warning.
import { useEffect } from "react";
import { QueryClient, QueryClientProvider, useQuery, useQueryClient } from "@tanstack/react-query";

function Page() {
  const client = useQueryClient();
  const { data } = useQuery({ queryKey: ["k"], queryFn: () => ({ on: 1 }) });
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
