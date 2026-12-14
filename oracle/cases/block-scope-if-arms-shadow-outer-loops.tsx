// oracle: react=loop
// oracle: default=tp
// #521: both arms of the `if` declare their own `y`; the test after reads the
// outer one.
import { useEffect, useState } from "react";

export function App({ c }: { c?: boolean }) {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y: any = null;
    if (c) {
      const y = 5;
      void y;
    } else {
      const y = 6;
      void y;
    }
    if (y === null) setN((k) => k + 1);
  });
  return <i>{n}</i>;
}
