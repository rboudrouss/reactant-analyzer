// oracle: react=converges
// #472: several JSX children are an array literal the JSX runtime builds
// (#440), handed to a component the analysis runs: its body decides, and it
// puts the function child on an `onClick`.
import { useState } from "react";

function Pair({ children }: { children: [() => void, number] }) {
  return <button onClick={children[0]}>{children[1]}</button>;
}

export function App() {
  const [n, setN] = useState(0);
  return (
    <Pair>
      {() => setN(n + 1)}
      {n}
    </Pair>
  );
}
