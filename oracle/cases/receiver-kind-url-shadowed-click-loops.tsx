// oracle: react=loop
// oracle: default=tp
// #475, the neighbour that loops: `URL` is the program's class here, not the
// realm's, so its `hostname` is what the class's getter returns, the button,
// whose `onClick` counts the state up after every render.
import { useEffect, useState } from "react";

let target: any = null;

class URL {
  constructor(public href: string) {}
  get hostname(): any {
    return target;
  }
}

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    new URL("https://example.com").hostname.click();
  });
  return (
    <button
      ref={(el) => {
        target = el;
      }}
      onClick={() => setN(n + 1)}
    >
      {n}
    </button>
  );
}
