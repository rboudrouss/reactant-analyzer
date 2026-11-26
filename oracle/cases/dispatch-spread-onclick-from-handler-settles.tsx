// oracle: react=converges
// #430: the neighbour of `dispatch-spread-onclick-loops` whose `click()` sits
// in another button's click handler: the spread's handler runs only when the
// user clicks, at an event's time.
import { useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const ref = useRef<HTMLButtonElement>(null);
  const props = { onClick: () => setN(n + 1) };
  return (
    <div>
      <button type="button" onClick={() => ref.current?.click()}>
        go
      </button>
      <button ref={ref} type="button" {...props}>
        {n}
      </button>
    </div>
  );
}
