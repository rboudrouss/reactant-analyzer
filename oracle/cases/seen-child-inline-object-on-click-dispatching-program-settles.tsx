// oracle: react=converges
// #472 in a program that dispatches events (`poke`, which nothing calls): the
// inline object is the child's input, whose closure is a listener of the
// child's `onClick`, as for the same object bound to a name (#407).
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

export function poke(el: HTMLElement) {
  el.click();
}
