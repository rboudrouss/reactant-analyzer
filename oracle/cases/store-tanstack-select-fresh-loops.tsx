// oracle: react=loop
// An inline `select` runs again at each render, and a `Date` is no plain data
// structural sharing keeps: `data` is new at each render.
import { useEffect, useState } from "react";
import { QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";

function Page() {
  const { data } = useQuery({ queryKey: ["d"], queryFn: () => 1, select: (d: number) => new Date(d) });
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
