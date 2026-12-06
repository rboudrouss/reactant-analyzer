// oracle: react=loop
// #470: the function itself is the spread source's member, destructured off
// the props object and called while `Leaf` renders.
import { useState } from "react";

function Leaf({ tick }: { tick: () => void }) {
  tick();
  return <p />;
}
function Mid(props: any) {
  return <Leaf {...props} />;
}
export function App() {
  const [n, setN] = useState(0);
  return (
    <>
      <Mid tick={() => setN(Math.random())} />
      {n}
    </>
  );
}
