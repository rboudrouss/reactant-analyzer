// oracle: react=loop
// oracle: default=tp
// #521: a `for` head binds its own `i`, and a body that redeclares the head's
// name binds another; the outer `i` and the head's are read where they are.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let i: any = 1;
    for (let i = 5; i < 6; i++) void i;
    for (let j: any = 1; j < 2; j = j === 1 ? (setN((k) => k + 1), 2) : 2) {
      let j = 5;
      void j;
    }
    if (i === 1) setN((k) => k + 1);
  });
  return <i>{n}</i>;
}
