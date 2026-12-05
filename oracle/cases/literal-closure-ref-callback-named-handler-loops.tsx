// oracle: react=loop
// #453's sixth neighbour: the closure calling the named handler is the `ref`
// of a host element `render` builds. React calls a new ref callback at every
// commit (#412), which writes a new value: no listener's write.
import { useState } from "react";

function Grid({ columns }: any) {
  return <div>{columns.map((c: any) => <span key={c.key}>{c.render(1)}</span>)}</div>;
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
      <T columns={[{ key: "a", render: (u: number) => <i ref={() => handleEdit(u)} /> }]} />
      {n}
    </>
  );
}
