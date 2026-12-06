// oracle: react=converges
// #472: a spread of an object literal onto a component the analysis runs
// hands it the literal's members as props (#470), which the component puts
// on an `onClick`.
import { useState } from "react";

function Seen({ onX }: { onX: () => void }) {
  return <button onClick={onX}>x</button>;
}

export function App() {
  const [n, setN] = useState(0);
  return (
    <>
      <Seen {...{ onX: () => setN(n + 1) }} />
      {n}
    </>
  );
}
