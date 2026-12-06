// oracle: react=loop
// #428: a closure's free `window` is the global window: the event it
// dispatches there reaches the window listener, which counts the state up at
// every run of an effect with no deps.
import { useEffect, useState } from "react";

export function App({ name = "form" }: { name?: string }) {
  const [n, setN] = useState(0);
  useEffect(() => {
    const on = () => setN((k) => k + 1);
    window.addEventListener(`${name}:reset`, on);
    return () => window.removeEventListener(`${name}:reset`, on);
  }, [name]);
  const fire = (type: string) => window.dispatchEvent(new window.Event(type));
  useEffect(() => {
    fire(`${name}:reset`);
  });
  return <form>{n}</form>;
}
