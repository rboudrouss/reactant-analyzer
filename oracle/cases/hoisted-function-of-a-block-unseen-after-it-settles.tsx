// oracle: react=converges
// oracle: default=tn
// #529: a block's declaration is not the name after the block.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    if (n >= 0) {
      function load() {
        setN(n + 1);
      }
    }
    load();
  }, [n]);
  return <i>{n}</i>;
}

function load() {}
