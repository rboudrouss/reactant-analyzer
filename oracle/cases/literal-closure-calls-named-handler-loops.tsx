// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #453's first neighbour: the literal's `render` calls the named closure in
// its own body. The receiver calls `render` while it renders: a write of a
// new value at every render.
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
              handleEdit(u);
              return null;
            },
          },
        ]}
      />
      {n}
    </>
  );
}
