// oracle: react=converges
// The writer handed to a child that calls it from a click only.
import useSWR from "swr";

function Child({ m }: any) {
  return <button onClick={() => m({ t: Math.random() }, false)}>go</button>;
}

export function App() {
  const { data, mutate } = useSWR("/k", null);
  return (
    <main>
      {String(data?.t)}
      <Child m={mutate} />
    </main>
  );
}
