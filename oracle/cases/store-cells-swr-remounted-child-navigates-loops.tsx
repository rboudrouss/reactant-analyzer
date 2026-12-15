// oracle: react=loop
// #539: the effect on the URL revalidates SWR's cache; the fresh answer keys a
// child, whose mount effect navigates. The page reads the cache, so the child
// may remount on a write of it: an edge into the URL.
import { useEffect } from "react";
import useSWR from "swr";
import { MemoryRouter, useNavigate, useSearchParams } from "react-router";

let c = 0;
const fetcher = (k: string) => Promise.resolve({ k, r: ++c });

function Child() {
  const navigate = useNavigate();
  useEffect(() => {
    navigate("/?q=" + ++c);
  }, []);
  return null;
}

function Panel() {
  const [sp] = useSearchParams();
  const { data, mutate } = useSWR("/k", fetcher);
  useEffect(() => {
    mutate();
  }, [sp]);
  return data ? <Child key={data.r} /> : <i>{sp.get("q")}</i>;
}

export function App() {
  return (
    <MemoryRouter>
      <Panel />
    </MemoryRouter>
  );
}
