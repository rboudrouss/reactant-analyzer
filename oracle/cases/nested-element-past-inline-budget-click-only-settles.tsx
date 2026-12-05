// oracle: react=converges
// The settling twin of `nested-element-past-inline-budget-loops`: the child
// analysed past the budget calls the setter only from a click.
import { useState } from "react";

function Quiet(props: any) {
  return <button onClick={() => props.onPick(Math.random())}>go</button>;
}
function Table({ columns, rows }: any) {
  return (
    <table>
      <tbody>
        {rows.map((r: any, i: number) => (
          <tr key={i}>
            {columns.map((c: any) => (
              <td key={c.key}>{c.render(r)}</td>
            ))}
          </tr>
        ))}
      </tbody>
    </table>
  );
}
export function App() {
  const [d, setD] = useState(0);
  return (
    <>
      <Table rows={[1]} columns={[{ key: "a", render: () => <div><Quiet onPick={(v: number) => setD(v)} /></div> }]} />
      {d}
    </>
  );
}
