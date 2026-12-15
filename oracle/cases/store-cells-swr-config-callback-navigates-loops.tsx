// oracle: react=loop
// #539: `SWRConfig`'s `onSuccess`, which SWR runs on every answer of every
// hook below it, navigates; the effect on the URL revalidates the cache. A
// program that reaches `SWRConfig` reads a write of SWR's cache as a write of
// every cell.
import { useEffect } from "react";
import useSWR, { SWRConfig } from "swr";
import { MemoryRouter, useNavigate, useSearchParams } from "react-router";

let c = 0;
const fetcher = (k: string) => Promise.resolve({ k });

function Panel() {
  const [sp] = useSearchParams();
  const { mutate } = useSWR("/k", fetcher);
  useEffect(() => {
    mutate();
  }, [sp]);
  return <i>{sp.get("q")}</i>;
}

function Config() {
  const navigate = useNavigate();
  return (
    <SWRConfig value={{ onSuccess: () => navigate("/?q=" + ++c) }}>
      <Panel />
    </SWRConfig>
  );
}

export function App() {
  return (
    <MemoryRouter>
      <Config />
    </MemoryRouter>
  );
}
