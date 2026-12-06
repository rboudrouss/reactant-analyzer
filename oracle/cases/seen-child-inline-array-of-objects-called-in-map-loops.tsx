// oracle: react=loop
// #472's neighbour: the component calls each entry's closure in a `map`
// while it renders.
import { useState } from "react";

function List({ items }: { items: { id: number; pick: () => void }[] }) {
  return (
    <ul>
      {items.map((it) => {
        it.pick();
        return <li key={it.id} />;
      })}
    </ul>
  );
}

export function App() {
  const [n, setN] = useState(0);
  return (
    <>
      <List items={[{ id: 1, pick: () => setN(Math.random()) }]} />
      {n}
    </>
  );
}
