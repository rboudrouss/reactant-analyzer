// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #440: as `children-function-called-in-render-loops`, the element the child
// function returns being one whose type the analysis does not resolve.
import { useState } from "react";

function Loud(p: any) {
  p.onCheckedChange(Math.random());
  return null;
}
function pick(): any {
  return Loud;
}
function Form({ children }: { children: (m: number) => any }) {
  return <form>{children(1)}</form>;
}
export function App() {
  const [c, setC] = useState(0);
  const C = pick();
  return (
    <>
      <Form>{() => <C onCheckedChange={setC} />}</Form>
      {c}
    </>
  );
}
