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
function Item({ onClick, children }: any) {
  return <button onClick={onClick}>{children}</button>;
}
function Grid({ columns }: any) {
  return <div>{columns.map((c: any) => <span key={c.key}>{c.render(1)}</span>)}</div>;
}
function pick(): any {
  return Grid;
}

export function HostNamed() {
  const [n, setN] = useState(0);
  const handleEdit = (u: number) => {
    setN(u);
  };
  return <Table rows={[1]} columns={[{ key: "a", render: (u: number) => <button onClick={() => handleEdit(u)}>{n}</button> }]} />;
}

export function CompNamed() {
  const [n, setN] = useState(0);
  const handleEdit = (u: number) => {
    setN(u);
  };
  return <Table rows={[1]} columns={[{ key: "a", render: (u: number) => <><Item onClick={() => handleEdit(u)}>{n}</Item></> }]} />;
}

export function UnseenReceiver() {
  const [n, setN] = useState(0);
  const handleEdit = (u: number) => {
    setN(u);
  };
  const T = pick();
  return <T columns={[{ key: "a", render: (u: number) => <button onClick={() => handleEdit(u)}>{n}</button> }]} />;
}
