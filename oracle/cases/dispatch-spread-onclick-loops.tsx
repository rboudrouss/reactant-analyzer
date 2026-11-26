// oracle: react=loop
// #430: a host button whose `onClick` comes from a spread, clicked by an
// effect that runs after every commit: React calls a spread's `on*` member as
// it calls a written one, the handler steps the state, and the effect clicks
// again. The spread's handler is a listener a dispatch reaches.
import { useEffect, useRef, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const ref = useRef<HTMLButtonElement>(null);
  const props = { onClick: () => setN(n + 1) };
  useEffect(() => {
    ref.current?.click();
  });
  return (
    <button ref={ref} {...props}>
      {n}
    </button>
  );
}
