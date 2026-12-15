// oracle: react=loop
// #539: the effect on the URL revalidates SWR's cache, and the render
// navigates to a URL built from the fresh answer (`<Navigate/>`). The render
// reads the cache: a write of the cache re-runs it, an edge into the URL.
import { useEffect } from "react";
import useSWR from "swr";
import { MemoryRouter, Navigate, useSearchParams } from "react-router";

let c = 0;
const fetcher = (k: string) => Promise.resolve({ k, r: ++c });

function Panel() {
  const [sp] = useSearchParams();
  const { data, mutate } = useSWR("/k", fetcher);
  useEffect(() => {
    mutate();
  }, [sp]);
  return data ? <Navigate to={"/?q=" + data.r} /> : <i>{sp.get("q")}</i>;
}

export function App() {
  return (
    <MemoryRouter>
      <Panel />
    </MemoryRouter>
  );
}
