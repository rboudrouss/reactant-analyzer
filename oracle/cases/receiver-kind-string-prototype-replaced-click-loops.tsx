// oracle: react=loop
// oracle: default=tp
// #475, the neighbour that loops: the program replaces
// `String.prototype.trim`, so a string's `trim` is no longer the language's
// and its result is whatever the program's returns, the button here, whose
// `onClick` counts the state up after every render.
import { useEffect, useState } from "react";

let target: any = null;

(String.prototype as any).trim = function () {
  return target;
};

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    (`#${n}`.trim() as any).click();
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
