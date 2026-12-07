// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #453's eighth neighbour: the handler a listener in `render` calls also
// reaches the receiver by another road, as a plain prop it calls while it
// renders.
import { useState } from "react";

function Grid({ columns, onEdit }: any) {
  onEdit(Math.random());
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
    <T
      onEdit={handleEdit}
      columns={[{ key: "a", render: (u: number) => <button onClick={() => handleEdit(u)}>{n}</button> }]}
    />
  );
}
