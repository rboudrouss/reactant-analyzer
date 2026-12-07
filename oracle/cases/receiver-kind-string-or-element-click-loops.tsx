// oracle: react=loop
// oracle: default=tp
// #475, the neighbour that loops: a receiver that is a string on one path
// and the button on the other may be an element; at run time it is the
// button, whose `onClick` counts the state up after every render.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const btn = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    const x: any = n < 0 ? `#${n}` : btn.current;
    x.click();
  });
  return (
    <button ref={btn} onClick={() => setN(n + 1)}>
      {n}
    </button>
  );
}
