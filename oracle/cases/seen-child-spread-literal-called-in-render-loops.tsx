// oracle: react=loop
// #472's neighbour: the spread literal's member is called while the
// component renders.
import { useState } from "react";

function Seen({ onX }: { onX: () => void }) {
  onX();
  return <p />;
}

export function App() {
  const [n, setN] = useState(0);
  return (
    <>
      <Seen {...{ onX: () => setN(Math.random()) }} />
      {n}
    </>
  );
}
