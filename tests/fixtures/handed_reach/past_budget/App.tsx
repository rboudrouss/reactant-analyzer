import { useState } from "react";

function Loud(props: any) {
  props.onPick(1);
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
  return <Table rows={[1]} columns={[{ key: "a", render: () => <><Loud onPick={(v: number) => setD(v + d)} /></> }]} />;
}
