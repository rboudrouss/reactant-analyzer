// oracle: react=loop
// oracle: default=tp
// #475, the neighbour that loops: `toLowerCase` is a method of a program
// class here, which returns the button, not a string: its `click` runs the
// button's `onClick`, which counts the state up after every render.
import { useEffect, useState } from "react";

let target: any = null;

class Finder {
  toLowerCase(): any {
    return target;
  }
}

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    new Finder().toLowerCase().click();
  });
  return (
    <button
      ref={(el) => {
        target = el;
      }}
      onClick={() => setN(n + 1)}
    >
      {n}
    </button>
  );
}
