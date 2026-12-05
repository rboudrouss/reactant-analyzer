// oracle: react=loop
// #434's neighbour. A program object holding the program's hook: the call
// runs that hook's body, whose own effect loops. A receiver no import
// settles still binds the one program hook of that name.
import { useEffect, useState } from "react";

function useLoop() {
  const [a, setA] = useState(0);
  useEffect(() => {
    setA(a + 1);
  }, [a]);
  return a;
}

const api = { useLoop };

export function App() {
  const v = api.useLoop();
  return <div>{v}</div>;
}
