// oracle: react=converges
// #472: an object literal handed to a component the analysis runs is that
// component's input, as the same object bound to a name is: `Seen` puts the
// closure on a button's `onClick`, which no render runs.
import { useState } from "react";

function Seen({ api }: { api: { tick: () => void } }) {
  return <button onClick={api.tick}>x</button>;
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
