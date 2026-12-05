// oracle: react=loop
// #460: `c.render` runs at the inlining budget (two `map` callbacks, then the
// call), and the element it returns holds `Loud` inside a fragment. `Loud`
// calls the parent's setter while it renders: the child must be analysed
// there, not dropped.
import { useState } from "react";

function Loud(props: any) {
  props.onPick(Math.random());
  return <i />;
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
      <Table rows={[1]} columns={[{ key: "a", render: () => <><Loud onPick={(v: number) => setD(v)} /></> }]} />
      {d}
    </>
  );
}
