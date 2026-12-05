// oracle: react=converges
// #453: the literal's `render` builds a button whose `onClick` calls a named
// closure. The code that receives the literal may call `render`, not the
// button's listener: `handleEdit` runs only on a click, which nothing fires.
import { useState } from "react";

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
      columns={[{ key: "a", render: (u: number) => <button onClick={() => handleEdit(u)}>{n}</button> }]}
    />
  );
}
