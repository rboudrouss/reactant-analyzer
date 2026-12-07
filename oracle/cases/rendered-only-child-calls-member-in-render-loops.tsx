// oracle: react=loop
// #492. `SeenCalls` creates no element and calls no hook, so nothing in its
// body says it is a component, but `App` renders it: it calls the parent's
// closure while it renders, with a new value each time. The analysis runs it
// where the element names it, and the claim is the placed row of its body.
import { useState } from "react";
function SeenCalls({ api }: { api: { tick: () => void } }) {
  api.tick();
  return null;
}
export function App() {
  const [n, setN] = useState(0);
  const api = { tick: () => setN(Math.random()) };
  return (
    <>
      <SeenCalls api={api} />
      {n}
    </>
  );
}
