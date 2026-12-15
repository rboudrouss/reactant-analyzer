// oracle: react=converges
// oracle: default=tn
// #539: the effect on the URL revalidates SWR's cache, and nothing the cache
// moves writes the URL: the fresh answer re-renders the page and the effect,
// whose only dependency is the URL, does not run again. SWR's cache and the
// URL are two cells of the store.
import { useEffect } from "react";
import useSWR from "swr";
import { MemoryRouter, useSearchParams } from "react-router";

let c = 0;
const fetcher = (k: string) => Promise.resolve({ k, r: ++c });

function Panel() {
  const [sp] = useSearchParams();
  const { data, mutate } = useSWR("/k", fetcher);
  useEffect(() => {
    mutate();
  }, [sp]);
  return <i>{String(data?.r)}</i>;
}

export function App() {
  return (
    <MemoryRouter>
      <Panel />
    </MemoryRouter>
  );
}
