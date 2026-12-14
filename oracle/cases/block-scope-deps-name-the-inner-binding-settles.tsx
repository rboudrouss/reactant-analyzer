// oracle: react=converges
// #521: the deps array in the block names the block's `y`, a number that never
// changes, not the outer object made at every render: the effect runs once.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const y = {};
  {
    const y = 1;
    useEffect(() => {
      setN((k) => k + 1);
    }, [y]);
  }
  return <i>{n}</i>;
}
