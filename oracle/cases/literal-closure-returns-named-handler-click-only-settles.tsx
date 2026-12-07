// oracle: react=converges
// oracle: default=tn
// oracle: warnUnfollowedHandOvers=fp
// The settling twin of `literal-closure-returns-named-handler-loops`: the
// receiver calls what `make` returns only from a click. The hand-over row
// stays (a tolerated fp).
import { useState } from "react";

function Grid({ columns }: any) {
  return (
    <div>
      {columns.map((c: any) => (
        <button key={c.key} onClick={() => c.make()(1)}>
          go
        </button>
      ))}
    </div>
  );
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
