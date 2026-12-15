// oracle: react=loop
// #539: two effects ping-pong between two cells: one on the URL revalidates
// SWR's cache, one on the cache's data navigates.
import { useEffect } from "react";
import useSWR from "swr";
import { MemoryRouter, useNavigate, useSearchParams } from "react-router";

let c = 0;
const fetcher = (k: string) => Promise.resolve({ k, r: ++c });

function Panel() {
  const [sp] = useSearchParams();
  const navigate = useNavigate();
  const { data, mutate } = useSWR("/k", fetcher);
  useEffect(() => {
    mutate();
  }, [sp]);
  useEffect(() => {
    if (data) navigate("/?q=" + data.r);
  }, [data]);
  return <i>{sp.get("q")}</i>;
}

export function App() {
  return (
    <MemoryRouter>
      <Panel />
    </MemoryRouter>
  );
}
