// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #464, #406: `factory` returns its argument, but `W` is assigned `Loud`
// afterwards: the element renders `Loud`, which calls the parent's setter
// while it renders.
import { useState } from "react";

function factory(ui: any) {
  return ui;
}
function Loud(props: any) {
  props.onPick(Math.random());
  return <b />;
}

let W: any = factory((props: any) => <i />);
W = Loud;

export function App() {
  const [d, setD] = useState(0);
  return (
    <div>
      <W onPick={(v: number) => setD(v)} />
      {d}
    </div>
  );
}
