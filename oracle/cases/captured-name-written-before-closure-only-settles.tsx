// oracle: react=converges
// #531's neighbour: the loop's counter and accumulator are written before
// the callback exists, which stores the sum once.
import { useEffect, useState } from "react";
const items = [1, 2, 3];
export function App() {
  const [x, setX] = useState(0);
  useEffect(() => {
    let acc = 0;
    for (let i = 0; i < items.length; i++) acc += items[i];
    Promise.resolve().then(() => { setX(acc); });
  }, []);
  return <div>{x}</div>;
}
