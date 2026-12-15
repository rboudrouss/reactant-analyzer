// oracle: react=loop
// #530: a `for…of` calls the `next` of the iterator its operand returns.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const it = {
    [Symbol.iterator]() {
      return {
        next() {
          setN(n + 1);
          return { done: true, value: undefined };
        },
      };
    },
  };
  for (const _ of it) {
    void _;
  }
  return <div>{n}</div>;
}
