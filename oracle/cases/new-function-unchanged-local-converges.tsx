// oracle: react=converges
// #530, the precision side: the function `new` runs writes the tested local
// the value it holds.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y = 1;
    const F: any = function () {
      y = 1;
    };
    void new F();
    if (y === 2) setN((c) => c + 1);
  });
  return <div>{n}</div>;
}
