// oracle: react=converges
// #455's neighbour. React's documented adjust-during-render idiom: `prev`
// takes `items` once and the guard dies. `items` is an array the parent
// passes, no closure: `setPrev(items)` stores it (#458 for a prop that may be
// a function).
import { useState } from "react";

function List({ items }: { items: number[] }) {
  const [prev, setPrev] = useState(items);
  const [n, setN] = useState(0);
  if (prev !== items) {
    setPrev(items);
    setN(0);
  }
  return <div>{n + prev.length}</div>;
}

const ITEMS = [1, 2];

export function App() {
  return <List items={ITEMS} />;
}
