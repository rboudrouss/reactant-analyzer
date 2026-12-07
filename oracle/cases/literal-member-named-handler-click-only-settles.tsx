// oracle: react=converges
// oracle: default=tn
// oracle: warnUnfollowedHandOvers=fp
// The settling twin of `literal-member-named-handler-loops`: the receiver
// calls the literal's `onEdit` only from a click, which nothing fires. The
// hand-over row stays (a tolerated fp): the analysis does not see the
// receiver, which may call it at any time.
import { useState } from "react";

function Grid({ columns }: any) {
  return (
    <div>
      {columns.map((c: any) => (
        <button key={c.key} onClick={() => c.onEdit(1)}>
          {c.render(1)}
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
  return <T columns={[{ key: "a", render: (u: number) => <i>{n + u}</i>, onEdit: handleEdit }]} />;
}
