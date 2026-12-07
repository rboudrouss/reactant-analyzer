// oracle: react=converges
// oracle: default=tn
// oracle: warnUnfollowedHandOvers=fp
// The settling twin of `handed-closure-returns-new-closure-loops`: the
// receiver calls what `make` returns only from a click. The hand-over row
// stays (a tolerated fp).
import { useState } from "react";

function Grid({ make }: any) {
  return <button onClick={() => make()()}>go</button>;
}
function pick(): any {
  return Grid;
}
export function App() {
  const [n, setN] = useState(0);
  const T = pick();
  return (
    <>
      <T make={() => () => setN(n + 1)} />
      {n}
    </>
  );
}
