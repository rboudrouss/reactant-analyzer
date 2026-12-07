// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// oracle: assume=packagePropsRunOnEvents fn
// oracle: assume=packagePropsRunOnEvents,programEventsMissPackageHandlers fn
// #453's fourth neighbour, package side: `render` hands a closure calling the
// named handler to a package's element, which calls it after every commit.
// The handler is handed over where the element is built, in a closure the
// receiver calls at any time. Under the assumption that a package calls a
// named prop only from an event, it is missed: its price.
import { useState } from "react";
import { EffectCalls } from "ext";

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
    <>
      <Table rows={[1]} columns={[{ key: "a", render: (u: number) => <EffectCalls fn={() => handleEdit(u)} /> }]} />
      {n}
    </>
  );
}
