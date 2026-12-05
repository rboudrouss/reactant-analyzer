// oracle: react=loop
// oracle: assume=packagePropsRunOnEvents fn
// oracle: assume=packagePropsRunOnEvents,programEventsMissPackageHandlers fn
// #440: the child function returns a package's element, which calls its
// `fn` after every commit. The setter is handed to package code: an Info
// row, the hand-over the analysis discloses. Under the assumption that a
// package calls a named prop only from an event, it is missed: its price.
import { useState } from "react";
import { EffectCalls } from "ext";

function Form({ children }: { children: (m: number) => any }) {
  return <form>{children(1)}</form>;
}
export function App() {
  const [c, setC] = useState(0);
  return (
    <>
      <Form>{() => <EffectCalls fn={() => setC(Math.random())} />}</Form>
      {c}
    </>
  );
}
