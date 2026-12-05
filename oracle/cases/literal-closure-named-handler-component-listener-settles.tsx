// oracle: react=converges
// #453: as the host-listener case, but the button is a program component's,
// which puts the `onClick` it receives on a host button. That component's
// analysis decides: a listener, run on a click nothing fires.
import { useState } from "react";

function Item({ onClick, children }: any) {
  return <button onClick={onClick}>{children}</button>;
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
  const [n, setN] = useState(0);
  const handleEdit = (u: number) => {
    setN(u + Math.random());
  };
  return (
    <Table
      rows={[1]}
      columns={[{ key: "a", render: (u: number) => <><Item onClick={() => handleEdit(u)}>{n}</Item></> }]}
    />
  );
}
