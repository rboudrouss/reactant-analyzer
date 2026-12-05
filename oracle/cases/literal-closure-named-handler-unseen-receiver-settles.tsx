// oracle: react=converges
// #453: the literal goes to a component the analysis does not resolve, which
// calls `render` while it renders. `render` only builds a button whose
// `onClick` calls the named closure: nothing clicks it, React renders once.
import { useState } from "react";

function Grid({ columns }: any) {
  return <div>{columns.map((c: any) => <span key={c.key}>{c.render(1)}</span>)}</div>;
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
  return <T columns={[{ key: "a", render: (u: number) => <button onClick={() => handleEdit(u)}>{n}</button> }]} />;
}
