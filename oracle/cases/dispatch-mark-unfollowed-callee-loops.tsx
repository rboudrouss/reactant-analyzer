// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #439: as `dispatch-mark-children-handover-loops`, with the setter handed to
// a program function the analysis does not follow (read off
// `Object.values`), which calls it while `Switch` renders.
import { useState } from "react";

const runners = { go: (f: (v: number) => void) => f(Math.random()) };

function Switch(props: { onCheckedChange: (v: number) => void }) {
  Object.values(runners)[0](props.onCheckedChange);
  return null;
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
