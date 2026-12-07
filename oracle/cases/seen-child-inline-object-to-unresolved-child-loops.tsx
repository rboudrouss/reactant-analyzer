// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #472's neighbour: the component the inline object is handed to passes it on
// to an element type the analysis does not resolve, which calls the closure
// while it renders: a hand-over row at that component's own element.
import { useState } from "react";

function Loud(p: any) {
  p.api.tick();
  return <p />;
}
function pick(): any {
  return Loud;
}
function Mid({ api }: { api: { tick: () => void } }) {
  const T = pick();
  return <T api={api} />;
}

export function App() {
  const [n, setN] = useState(0);
  return (
    <>
      <Mid api={{ tick: () => setN(Math.random()) }} />
      {n}
    </>
  );
}

export function poke(el: HTMLElement) {
  el.click();
}
