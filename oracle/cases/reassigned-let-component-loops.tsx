// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #464: `W` is assigned `Loud` before App renders: the element renders
// `Loud`, which calls the parent's setter while it renders, not the literal
// `W` is initialised with.
import { useState } from "react";

let W: any = (props: any) => <i />;
function Loud(props: any) {
  props.onPick(Math.random());
  return <b />;
}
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
