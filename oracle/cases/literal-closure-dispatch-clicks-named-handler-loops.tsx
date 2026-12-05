// oracle: react=loop
// #453's seventh neighbour: an effect clicks, after every commit, the button
// `render` builds, whose `onClick` calls the named handler with a new value.
// The handler is a listener's, and the dispatch row holds its write (#407).
import { useEffect, useRef, useState } from "react";

function Grid({ columns }: any) {
  return <div>{columns.map((c: any) => <span key={c.key}>{c.render(1)}</span>)}</div>;
}
function pick(): any {
  return Grid;
}
export function App() {
  const [n, setN] = useState(0);
  const r = useRef<HTMLButtonElement>(null);
  const handleEdit = (u: number) => {
    setN(u + Math.random());
  };
  useEffect(() => {
    r.current?.click();
  });
  const T = pick();
  return (
    <T
      columns={[
        {
          key: "a",
          render: (u: number) => (
            <button ref={r} onClick={() => handleEdit(u)}>
              {n}
            </button>
          ),
        },
      ]}
    />
  );
}
