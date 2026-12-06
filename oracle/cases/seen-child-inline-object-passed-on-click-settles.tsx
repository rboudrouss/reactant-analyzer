// oracle: react=converges
// #472: the component the inline object is handed to passes it on to another
// component the analysis runs, which puts the closure on an `onClick`.
import { useState } from "react";

function Leaf({ api }: { api: { tick: () => void } }) {
  return <button onClick={api.tick}>x</button>;
}
function Mid({ api }: { api: { tick: () => void } }) {
  return <Leaf api={api} />;
}

export function App() {
  const [n, setN] = useState(0);
  return (
    <>
      <Mid api={{ tick: () => setN(n + 1) }} />
      {n}
    </>
  );
}
