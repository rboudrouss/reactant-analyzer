// oracle: react=converges
// The settling twin of `spread-props-member-called-in-seen-child-render-loops`
// (#470): the member read through the spread lands on a button's `onClick`.
import { useState } from "react";

function Leaf({ api }: { api: { tick: () => void } }) {
  return <button onClick={api.tick}>x</button>;
}
function Mid(props: any) {
  return <Leaf {...props} />;
}
export function App() {
  const [n, setN] = useState(0);
  const api = { tick: () => setN(n + 1) };
  return (
    <>
      <Mid api={api} />
      {n}
    </>
  );
}
