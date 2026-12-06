// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #453's third neighbour: the literal's closure returns the named closure.
// The receiver calls what it gets back while it renders.
import { useState } from "react";

function Grid({ columns }: any) {
  return <div>{columns.map((c: any) => <span key={c.key}>{c.make()(1)}</span>)}</div>;
}
function pick(): any {
  return Grid;
}
export function App() {
  const [n, setN] = useState(0);
  const handleEdit = (u: number) => {
    setN(u + Math.random());
  };
  const T = pick();
  return (
    <>
      <T columns={[{ key: "a", make: () => handleEdit }]} />
      {n}
    </>
  );
}
