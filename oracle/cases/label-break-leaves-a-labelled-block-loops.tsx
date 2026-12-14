// oracle: react=loop
// oracle: default=tp
// #524: `break l` leaves the labelled block for the code after it, which reads
// `y` as the block left it.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y = 1;
    l: {
      if (y === 1) {
        y = 2;
        break l;
      }
      return;
    }
    if (y === 2) setN((c) => c + 1);
  });
  return <i>{n}</i>;
}
