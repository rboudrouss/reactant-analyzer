// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #453's fifth neighbour: `render` builds a closure calling the named handler
// and calls it at once. The receiver calls `render` while it renders.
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
      <T
        columns={[
          {
            key: "a",
            render: (u: number) => {
              (() => handleEdit(u))();
              return null;
            },
          },
        ]}
      />
      {n}
    </>
  );
}
