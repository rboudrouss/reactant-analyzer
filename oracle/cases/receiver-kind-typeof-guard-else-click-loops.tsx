// oracle: react=loop
// oracle: default=tp
// #475, the neighbour that loops: where `typeof x === "string"` fails, `x`
// is anything but a string, the button here, whose `onClick` counts the
// state up after every render.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const btn = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    const x: any = btn.current;
    if (typeof x === "string") document.title = x.replace("-", " ");
    else x.click();
  });
  return (
    <button ref={btn} onClick={() => setN(n + 1)}>
      {n}
    </button>
  );
}
