// oracle: react=perpetual
// The effect on `[data]` stores a new value into the query `data` reads, through
// the client's `setQueryData`. TanStack notifies the observer from a
// `setTimeout(cb, 0)` of its own, so the program re-renders once per timer
// callback for ever: perpetual, not a loop React stops (docs/semantics.md §5).
// The analyzer's Warning on it is pinned in `tests/library_stores.rs`.
import { useEffect } from "react";
import { QueryClient, QueryClientProvider, useQuery, useQueryClient } from "@tanstack/react-query";

function Page() {
  const client = useQueryClient();
  const { data } = useQuery({ queryKey: ["k"], queryFn: () => 1 });
  useEffect(() => {
    client.setQueryData(["k"], { on: Math.random() });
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
