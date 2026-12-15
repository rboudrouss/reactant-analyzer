// oracle: react=loop
// #539: two keys of one cache ping-pong: the data of each revalidates the
// other. One cell per library keeps both keys in SWR's cell.
import { useEffect } from "react";
import useSWR from "swr";

let c = 0;
const fetcher = (k: string) => Promise.resolve({ k, r: ++c });

export function App() {
  const a = useSWR("/a", fetcher);
  const b = useSWR("/b", fetcher);
  useEffect(() => {
    b.mutate();
  }, [a.data]);
  useEffect(() => {
    a.mutate();
  }, [b.data]);
  return (
    <i>
      {String(a.data?.r)}
      {String(b.data?.r)}
    </i>
  );
}
