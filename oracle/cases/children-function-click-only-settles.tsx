// oracle: react=converges
// #440's settling neighbour: the element the child function returns calls
// the setter only from a click, which nothing fires. React renders once.
import { useState } from "react";

function Quiet(p: { onCheckedChange: (v: number) => void }) {
  return <button onClick={() => p.onCheckedChange(Math.random())}>go</button>;
}
function Form({ children }: { children: (m: number) => any }) {
  return <form>{children(1)}</form>;
}
export function App() {
  const [c, setC] = useState(0);
  return (
    <>
      <Form>{() => <Quiet onCheckedChange={setC} />}</Form>
      {c}
    </>
  );
}
