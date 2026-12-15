// oracle: react=loop
// #539, the neighbour that loops: the effect on the URL revalidates SWR's
// cache, and the hook's `onSuccess`, which SWR runs on each answer, navigates.
// The callback is walked at the hook, in the render of a component that reads
// SWR's cache: a write of the cache is an edge into the URL.
import { useEffect } from "react";
import useSWR from "swr";
import { MemoryRouter, useNavigate, useSearchParams } from "react-router";

let c = 0;
const fetcher = (k: string) => Promise.resolve({ k });

function Panel() {
  const [sp] = useSearchParams();
  const navigate = useNavigate();
  const { mutate } = useSWR("/k", fetcher, {
    onSuccess: () => navigate("/?q=" + ++c),
  });
  useEffect(() => {
    mutate();
  }, [sp]);
  return <i>{sp.get("q")}</i>;
}

export function App() {
  return (
    <MemoryRouter>
      <Panel />
    </MemoryRouter>
  );
}
