// oracle: react=converges
// #440's neighbour: `Form` never calls its `children`, so the element the
// child function would return never renders. React renders once.
import { useState } from "react";

function Loud(p: { onCheckedChange: (v: number) => void }) {
  p.onCheckedChange(Math.random());
  return null;
}
function Form(_: { children: (m: number) => any }) {
  return <form />;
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
