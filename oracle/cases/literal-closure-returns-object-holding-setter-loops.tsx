// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #425: a literal's closure returns an object it allocates, holding the
// setter; the receiver calls that member while it renders.
import { useState } from "react";

function Grid({ columns }: any) {
  return <div>{columns.map((c: any) => <span key={c.key}>{c.make().go(Math.random())}</span>)}</div>;
}
function pick(): any {
  return Grid;
}
export function App() {
  const [n, setN] = useState(0);
  const T = pick();
  return (
    <>
      <T columns={[{ key: "a", make: () => ({ go: setN }) }]} />
      {n}
    </>
  );
}
