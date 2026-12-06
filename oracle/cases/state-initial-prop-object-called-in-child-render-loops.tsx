// oracle: react=loop
// oracle: known=fn #471
// The child keeps the object its parent hands it as a slot's initial value
// and calls its closure, through the slot, while it renders.
import { useState } from "react";

function Keeper({ api }: { api: { tick: () => void } }) {
  const [kept] = useState(api);
  kept.tick();
  return <p />;
}
export function App() {
  const [n, setN] = useState(0);
  const api = { tick: () => setN(Math.random()) };
  return (
    <>
      <Keeper api={api} />
      {n}
    </>
  );
}
