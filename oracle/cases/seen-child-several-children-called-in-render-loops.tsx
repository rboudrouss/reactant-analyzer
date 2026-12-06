// oracle: react=loop
// #472's neighbour: the component calls the function child it receives among
// several while it renders.
import { useState } from "react";

function Pair({ children }: { children: [() => void, number] }) {
  children[0]();
  return <p>{children[1]}</p>;
}

export function App() {
  const [n, setN] = useState(0);
  return (
    <Pair>
      {() => setN(Math.random())}
      {n}
    </Pair>
  );
}
