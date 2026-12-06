// oracle: react=loop
// #472's neighbour: the component the inline object is handed to calls its
// closure while it renders; its own analysis claims the loop.
import { useState } from "react";

function Seen({ api }: { api: { tick: () => void } }) {
  api.tick();
  return <p />;
}

export function App() {
  const [n, setN] = useState(0);
  return (
    <>
      <Seen api={{ tick: () => setN(Math.random()) }} />
      {n}
    </>
  );
}
