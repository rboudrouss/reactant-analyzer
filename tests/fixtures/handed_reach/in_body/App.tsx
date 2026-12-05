import { useState } from "react";

function Grid({ columns }: any) {
  return <div>{columns.map((c: any) => <span key={c.key}>{c.render(1)}</span>)}</div>;
}
function pick(): any {
  return Grid;
}
function Loud(p: any) {
  p.onAny(1);
  return null;
}
function pickChild(): any {
  return Loud;
}

export function Direct() {
  const [n, setN] = useState(0);
  const handleEdit = (u: number) => {
    setN(u);
  };
  const T = pick();
  return (
    <T
      columns={[
        {
          key: "a",
          render: (u: number) => {
            handleEdit(u);
            return n;
          },
        },
      ]}
    />
  );
}

export function Member() {
  const [n, setN] = useState(0);
  const handleEdit = (u: number) => {
    setN(u);
  };
  const T = pick();
  return <T columns={[{ key: "a", render: () => n, onEdit: handleEdit }]} />;
}

export function UnseenChild() {
  const [n, setN] = useState(0);
  const handleEdit = (u: number) => {
    setN(u);
  };
  const T = pick();
  const U = pickChild();
  return <T columns={[{ key: "a", render: (u: number) => <U onAny={() => handleEdit(u + n)} /> }]} />;
}
