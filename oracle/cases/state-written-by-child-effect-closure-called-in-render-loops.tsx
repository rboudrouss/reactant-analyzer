// oracle: react=loop
// oracle: known=fn #486
// The child's effect stores the parent's closure through the parent's
// setter; the parent's render calls it through the slot.
import { useEffect, useState } from "react";

function Child({ onSet, bump }: any) {
  useEffect(() => {
    onSet({ tick: bump });
  }, []);
  return <p />;
}

export function App() {
  const [n, setN] = useState(0);
  const [s, setS] = useState<any>({ tick() {} });
  s.tick();
  return (
    <>
      {n}
      <Child onSet={setS} bump={() => setN(Math.random())} />
    </>
  );
}
