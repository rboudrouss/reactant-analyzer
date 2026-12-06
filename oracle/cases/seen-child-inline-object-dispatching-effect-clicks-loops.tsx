// oracle: react=loop
// #472 with a dispatch that reaches the listener: the child clicks its own
// button after every commit, which runs the inline object's closure; the
// dispatching call holds the listener's write.
import { useEffect, useRef, useState } from "react";

function Seen({ api }: { api: { tick: () => void } }) {
  const r = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    r.current?.click();
  });
  return (
    <button ref={r} onClick={api.tick}>
      x
    </button>
  );
}

export function App() {
  const [n, setN] = useState(0);
  return (
    <>
      <Seen api={{ tick: () => setN(n + 1) }} />
      {n}
    </>
  );
}
