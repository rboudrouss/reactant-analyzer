// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #440: a function written as the JSX child of a program component is its
// `children` prop. `Form` calls it while it renders; the element it returns
// calls the owner's setter while it renders: a new value at every render.
import { useState } from "react";

function Loud(p: { onCheckedChange: (v: number) => void }) {
  p.onCheckedChange(Math.random());
  return null;
}
function Form({ children }: { children: (m: number) => any }) {
  return <form>{children(1)}</form>;
}
export function App() {
  const [c, setC] = useState(0);
  return (
    <>
      <Form>{() => <Loud onCheckedChange={setC} />}</Form>
      {c}
    </>
  );
}
