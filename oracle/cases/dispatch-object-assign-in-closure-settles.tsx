// oracle: react=converges
// #428: `Object.assign` is the language's method wherever `Object` is the
// global, a closure's body included: it dispatches no event, so the window
// listener never runs and the render settles.
import { useEffect, useState } from "react";

export function App({ name = "form" }: { name?: string }) {
  const [n, setN] = useState(0);
  useEffect(() => {
    const on = () => setN((k) => k + 1);
    window.addEventListener(`${name}:reset`, on);
    return () => window.removeEventListener(`${name}:reset`, on);
  }, [name]);
  const props = (path: string) => Object.assign({ name: path }, { id: path });
  return <form>{n} {props("a").name}</form>;
}
