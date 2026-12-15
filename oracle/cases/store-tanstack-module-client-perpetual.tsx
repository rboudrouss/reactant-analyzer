// oracle: react=perpetual
// A client the module holds, reached without `useQueryClient`: the effect on
// `[data]` writes the query through it. TanStack notifies from its timers.
import { useEffect } from "react";
import { QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";

const queryClient = new QueryClient();

function Page() {
  const { data } = useQuery({ queryKey: ["k"], queryFn: () => 1 });
  useEffect(() => {
    queryClient.setQueryData(["k"], { on: Math.random() });
  }, [data]);
  return <main>{String(data)}</main>;
}

export function App() {
  return (
    <QueryClientProvider client={queryClient}>
      <Page />
    </QueryClientProvider>
  );
}
