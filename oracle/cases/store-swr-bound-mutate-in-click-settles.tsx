// oracle: react=converges
// The bound `mutate` runs from a click handler only: no user input, no write.
import useSWR from "swr";

const fetcher = (k: string) => Promise.resolve({ k });

export function App() {
  const { data, mutate } = useSWR("/k", fetcher);
  return <button onClick={() => mutate({ on: Math.random() }, false)}>{String(data)}</button>;
}
