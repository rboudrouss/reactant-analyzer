// oracle: react=loop
// oracle: default=tp
// #501: the `eval` in `bump` assigns the `y` of the effect it closes over.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y = 1;
    const bump = () => {
      eval("y = 2");
    };
    bump();
    if (y === 2) setN((c) => c + 1);
  });
  return <i>{n}</i>;
}
