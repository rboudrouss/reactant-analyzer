// oracle: react=loop
// #483's neighbour: the element is written in `App`, inside the function
// `Form` calls while it renders, so `Form`'s re-render builds it anew with a
// new object.
import { useEffect, useState } from "react";

function Loud({ onX, val }: { onX: (f: (n: number) => number) => void; val: { s: number } }) {
  useEffect(() => {
    onX((v) => v + 1);
  }, [val]);
  return null;
}

function Form({ children }: { children: (set: any, o: { s: number }) => any }) {
  const [s, setS] = useState(0);
  return <div>{children(setS, { s })}</div>;
}

export function App() {
  return <Form>{(set, o) => <Loud onX={set} val={o} />}</Form>;
}
