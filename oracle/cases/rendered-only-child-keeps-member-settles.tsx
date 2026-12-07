// oracle: react=converges
// #492, the twin: `Keeps` is rendered as `SeenCalls` is, but only builds a
// closure over the parent's member and never calls it. Followed, its body
// writes nothing while it renders.
import { useState } from "react";
function Keeps({ api }: { api: { tick: () => void } }) {
  const later = () => api.tick();
  return later ? null : null;
}
export function App() {
  const [n, setN] = useState(0);
  const api = { tick: () => setN(Math.random()) };
  return (
    <>
      <Keeps api={api} />
      {n}
    </>
  );
}
