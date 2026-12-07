// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #453's second neighbour: the named closure is itself a member of the
// literal, next to `render`. The receiver calls it while it renders.
import { useState } from "react";

function Grid({ columns }: any) {
  return (
    <div>
      {columns.map((c: any) => (
        <span key={c.key}>
          {c.onEdit(1)}
          {c.render(1)}
        </span>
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
  return <T columns={[{ key: "a", render: (u: number) => <button>{n + u}</button>, onEdit: handleEdit }]} />;
}
