// oracle: react=loop
// #483's neighbour: the dep is the parent's state handed down as a prop, and
// the effect writes it back with a new value.
import { useEffect, useState } from "react";

function Child({ n, onSet }: { n: number; onSet: (v: number) => void }) {
  useEffect(() => {
    onSet(n + 1);
  }, [n]);
  return null;
}

export function App() {
  const [n, setN] = useState(0);
  return <Child n={n} onSet={setN} />;
}
