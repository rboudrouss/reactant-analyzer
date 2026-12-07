// oracle: react=loop
// oracle: default=tp
// #475, the neighbour that loops: the receiver of the helper's `click` is its
// parameter, and the effect hands it the button: the kind of a parameter is
// what its callers pass, an element here, so the click runs the button's
// `onClick`, which counts the state up after every render.
import { useEffect, useRef, useState } from "react";

function press(x: any) {
  x.click();
}

export function App() {
  const [n, setN] = useState(0);
  const btn = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    press(btn.current);
  });
  return (
    <button ref={btn} onClick={() => setN(n + 1)}>
      {n}
    </button>
  );
}
