// oracle: react=loop
// oracle: known=fn #448
// #448: the effect calls a function read off a table under a key the
// analysis does not know: it does not resolve the callee, a program
// function that clicks the button. The click counts the state up at every run of an effect with no deps.
import { useEffect, useRef, useState } from "react";

const actions = {
  fire(el: HTMLElement) {
    el.click();
  },
};
const table: Record<string, (el: HTMLElement) => void> = { a: actions.fire };

export function App() {
  const [n, setN] = useState(0);
  const ref = useRef<HTMLButtonElement>(null);
  const k = Math.random() < 2 ? "a" : "b";
  useEffect(() => {
    if (ref.current) table[k](ref.current);
  });
  return (
    <button ref={ref} onClick={() => setN(n + 1)}>
      {n}
    </button>
  );
}
