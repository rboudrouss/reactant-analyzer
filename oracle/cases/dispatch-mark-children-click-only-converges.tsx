// oracle: react=converges
// oracle: default=tn
// oracle: warnUnfollowedHandOvers=fp
// #439's settling neighbour: the child the analysis does not resolve calls
// the handed setter only from a click, which nothing fires. React renders
// once. The hand-over row stays (a tolerated fp): the analysis does not see
// the child, which may call it at any time, a render included.
import { useState } from "react";

function Quiet(p: any) {
  return <button onClick={() => p.onCheckedChange(Math.random())}>go</button>;
}
function pick(): any {
  return Quiet;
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
