// oracle: react=loop
// #471: the slot's value handed to a child as a prop is the object the
// slot holds; the child calls its closure while it renders.
import { useState } from "react";

function Child({ s }: { s: { tick: () => void } }) {
  s.tick();
  return <p />;
}

export function App() {
  const [n, setN] = useState(0);
  const [s] = useState({ tick: () => setN(Math.random()) });
  return (
    <>
      <Child s={s} />
      {n}
    </>
  );
}
