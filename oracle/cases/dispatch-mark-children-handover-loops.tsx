// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #439: `Inner` hands its parent's setter, inside the closure it passes as
// `children`, to a child it renders through a value the analysis does not
// resolve; that child calls it while it renders. A dispatching call elsewhere
// (`poke`, which nothing calls) must not make the hand-over row a listener's:
// what a literal holds is ⊤ on its own, and no dispatch row holds it.
import { useState } from "react";

function Loud(p: any) {
  p.onCheckedChange(Math.random());
  return null;
}
function pick(): any {
  return Loud;
}
function Switch(props: any) {
  const C = pick();
  return <C {...props} />;
}
function Form({ children }: { children: (m: number) => any }) {
  return <form>{children(1)}</form>;
}
function Inner({ setChoose }: { setChoose: (v: number) => void }) {
  return <Form>{() => <Switch onCheckedChange={setChoose} />}</Form>;
}
export function App() {
  const [c, setC] = useState(0);
  return (
    <>
      <Inner setChoose={(v) => setC(v)} />
      {c}
    </>
  );
}

export function poke(el: HTMLElement) {
  el.click();
}
