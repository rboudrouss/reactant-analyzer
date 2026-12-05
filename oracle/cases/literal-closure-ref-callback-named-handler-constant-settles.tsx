// oracle: react=converges
// The settling twin of `literal-closure-ref-callback-named-handler-loops`:
// the ref callback writes a constant, which React bails out on after the
// first commit.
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
    setN(u);
  };
  const T = pick();
  return (
    <>
      <T columns={[{ key: "a", render: (u: number) => <i ref={() => handleEdit(u)} /> }]} />
      {n}
    </>
  );
}
