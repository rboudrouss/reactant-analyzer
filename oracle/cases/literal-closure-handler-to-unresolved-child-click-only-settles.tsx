// oracle: react=converges
// oracle: default=tn
// oracle: warnUnfollowedHandOvers=fp
// The settling twin of `literal-closure-handler-to-unresolved-child-loops`:
// the child the analysis does not resolve calls the closure only from a
// click. The hand-over row stays (a tolerated fp).
import { useState } from "react";

function Quiet(p: any) {
  return <button onClick={() => p.onAny(Math.random())}>go</button>;
}
function Grid({ columns }: any) {
  return <div>{columns.map((c: any) => <span key={c.key}>{c.render(1)}</span>)}</div>;
}
function pick(): any {
  return Grid;
}
function pickChild(): any {
  return Quiet;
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
