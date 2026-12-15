// oracle: react=loop
// A provider's `fallback` built from the parent's state: the child's effect on
// `data` bumps that state, which hands a new fallback, which is `data`.
import { useEffect, useState } from "react";
import useSWR, { SWRConfig } from "swr";

function Inner({ bump }: any) {
  const { data } = useSWR("/k", null);
  useEffect(() => {
    bump();
  }, [data]);
  return <i>{String(data?.n)}</i>;
}

export function App() {
  const [n, setN] = useState(0);
  return (
    <SWRConfig value={{ fallback: { "/k": { n } } }}>
      <Inner bump={() => setN((c) => c + 1)} />
    </SWRConfig>
  );
}
