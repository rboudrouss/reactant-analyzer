// oracle: react=loop
// oracle: default=tp
// #521: the inner block's `let y` is another binding, so after the block `y`
// is still the outer `1` and the effect writes after every render.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y: any = 1;
    {
      let y = 5;
      void y;
    }
    if (y === 1) setN((c) => c + 1);
  });
  return <i>{n}</i>;
}
