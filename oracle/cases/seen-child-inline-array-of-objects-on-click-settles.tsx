// oracle: react=converges
// #472: an array of object literals handed to a component the analysis runs
// is that component's input; each entry's closure lands on an `onClick`.
import { useState } from "react";

function List({ items }: { items: { id: number; pick: () => void }[] }) {
  return (
    <ul>
      {items.map((it) => (
        <li key={it.id} onClick={it.pick}>
          {it.id}
        </li>
      ))}
    </ul>
  );
}

export function App() {
  const [n, setN] = useState(0);
  return (
    <>
      <List
        items={[
          { id: 1, pick: () => setN(1) },
          { id: 2, pick: () => setN(2) },
        ]}
      />
      {n}
    </>
  );
}
