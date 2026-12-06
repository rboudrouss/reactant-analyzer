// oracle: react=loop
// #470: `Mid` hands its props on through a spread; the props object `Leaf`
// receives holds the spread's source, whose `api` `Leaf` destructures and
// calls while it renders.
import { useState } from "react";

function Leaf({ api }: { api: { tick: () => void } }) {
  api.tick();
  return <p />;
}
function Mid(props: any) {
  return <Leaf {...props} />;
}
export function App() {
  const [n, setN] = useState(0);
  const api = { tick: () => setN(Math.random()) };
  return (
    <>
      <Mid api={api} />
      {n}
    </>
  );
}
