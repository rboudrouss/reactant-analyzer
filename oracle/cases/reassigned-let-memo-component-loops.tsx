// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #464: `W` is assigned `Loud` after the `memo` of `Quiet`: the element
// renders `Loud`, which calls the parent's setter while it renders.
import { memo, useState } from "react";

function Quiet(props: any) {
  return <i />;
}
function Loud(props: any) {
  props.onPick(Math.random());
  return <b />;
}

let W: any = memo(Quiet);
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
