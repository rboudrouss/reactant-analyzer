// oracle: react=loop
// oracle: known=fn #448
// #448: a method called through a computed name may be any method: here
// the element's `click`, which runs the button's `onClick` before it
// returns. Counted up at every run of an effect with no deps.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const ref = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    (ref.current as any)?.["cli" + "ck"]();
  });
  return (
    <button ref={ref} onClick={() => setN(n + 1)}>
      {n}
    </button>
  );
}
