// oracle: react=loop
// `App` mounts `A` or `B` on the cached value, and hands both a closure that
// flips it through `App`'s own `mutate`; each child calls it on mount, which
// mounts the other child, which flips it back (#508).
import { useEffect, useMemo } from "react";
import useSWR from "swr";

function A({ flip }: any) {
  useEffect(() => {
    flip();
  }, []);
  return <i />;
}

function B({ flip }: any) {
  useEffect(() => {
    flip();
  }, []);
  return <b />;
}

export function App() {
  const { data, mutate } = useSWR("/k", null);
  const cur = useMemo(() => (data ? data.on : null), [data]);
  const flip = () => mutate((d: any) => ({ on: !d?.on }), { revalidate: false });
  return <main>{cur ? <A flip={flip} /> : <B flip={flip} />}</main>;
}
