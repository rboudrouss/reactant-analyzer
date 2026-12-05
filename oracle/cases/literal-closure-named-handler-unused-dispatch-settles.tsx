// oracle: react=converges
// The `_d` twin of `literal-closure-named-handler-unseen-receiver-settles`:
// the program also dispatches (`poke`, which nothing calls), so a listener's
// write is ⊤ for its rows; nothing clicks the button, React renders once.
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

export function poke(el: HTMLElement) {
  el.click();
}
