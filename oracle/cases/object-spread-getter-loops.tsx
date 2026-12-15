// oracle: react=loop
// #530: an object spread reads each own member of its source, through its
// getter.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  const copy = {
    ...{
      get v() {
        setN(n + 1);
        return 1;
      },
    },
  };
  return <div>{n}{copy.v}</div>;
}
