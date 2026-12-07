// oracle: react=loop
// `App` reads the key and mounts `A` under a key it decides; each `A`'s
// mount-only effect flips the key through its own bound `mutate`. Every flip
// remounts `A`, whose mount flips it again: React stops it ("Maximum update
// depth exceeded"), thrown under SWR's `async` mutate.
import { useEffect } from "react";
import useSWR from "swr";

function A() {
  const { mutate } = useSWR("/k", null);
  useEffect(() => {
    mutate((d: any) => ({ on: !d?.on }), { revalidate: false });
  }, []);
  return <i />;
}

export function App() {
  const { data } = useSWR("/k", null);
  return <main>{data?.on ? <A key="x" /> : <A key="y" />}</main>;
}
