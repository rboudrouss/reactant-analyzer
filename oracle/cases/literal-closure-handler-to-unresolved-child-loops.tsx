// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #453's fourth neighbour: `render` hands a closure calling the named handler
// to a child the analysis does not resolve, which calls it while it renders.
import { useState } from "react";

function Loud(p: any) {
  p.onAny(Math.random());
  return null;
}
function Grid({ columns }: any) {
  return <div>{columns.map((c: any) => <span key={c.key}>{c.render(1)}</span>)}</div>;
}
function pick(): any {
  return Grid;
}
function pickChild(): any {
  return Loud;
}
export function App() {
  const [n, setN] = useState(0);
  const handleEdit = (u: number) => {
    setN(u);
  };
  const T = pick();
  const U = pickChild();
  return (
    <>
      <T columns={[{ key: "a", render: (u: number) => <U onAny={(v: number) => handleEdit(u + v)} /> }]} />
      {n}
    </>
  );
}
