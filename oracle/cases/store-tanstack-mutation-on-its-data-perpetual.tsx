// oracle: react=perpetual
// The effect on `[m.data]` runs the mutation again, which answers a new value.
import { useEffect } from "react";
import { QueryClient, QueryClientProvider, useMutation } from "@tanstack/react-query";

function Page() {
  const m = useMutation({ mutationFn: async () => ({ r: Math.random() }) });
  useEffect(() => {
    m.mutate();
  }, [m.data]);
  return <main>{String(m.data)}</main>;
}

const client = new QueryClient();

export function App() {
  return (
    <QueryClientProvider client={client}>
      <Page />
    </QueryClientProvider>
  );
}
