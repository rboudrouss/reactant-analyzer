import { useState } from "react";
function Leaf({ items }: any) { return <i>{items.length}</i>; }
function Child({ items, set }: any) { return <div><button onClick={() => set([1, 2])}>x</button><Leaf items={items} /></div>; }
function Other() { return <b>o</b>; }
export function App() {
  const [items, setItems] = useState([0]);
  let total = 0;
  for (const x of items) total += 1;
  return <div><p>{total}</p><Child items={items} set={setItems} /><Other /><Other /><Other /></div>;
}
