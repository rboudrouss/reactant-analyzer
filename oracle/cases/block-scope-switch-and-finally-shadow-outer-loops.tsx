// oracle: react=loop
// oracle: default=tp
// #521: a `switch` is one scope for all its cases, a `finally` block another;
// neither `y` is the outer one, which the test reads.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y: any = 1;
    switch (1) {
      case 1:
        let y = 5;
        void y;
    }
    try {
      void 0;
    } finally {
      const y = 6;
      void y;
    }
    if (y === 1) setN((k) => k + 1);
  });
  return <i>{n}</i>;
}
