// oracle: react=loop
// oracle: default=tp
// #524: `break l` from a loop nested in the labelled block leaves both.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y = 1;
    l: {
      for (let i = 0; i < 3; i++) {
        y = 2;
        break l;
      }
      return;
    }
    if (y === 2) setN((c) => c + 1);
  });
  return <i>{n}</i>;
}
