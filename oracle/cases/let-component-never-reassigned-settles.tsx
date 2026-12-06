// oracle: react=converges
// #464, the other side: a `let` the program never assigns again is the
// literal it is initialised with, which hands its props to a host
// `<button>`.
import { useState } from "react";

let Pick: any = (props: any) => <button {...props} />;

export function App() {
  const [n, setN] = useState(0);
  return <Pick onClick={() => setN(n + 1)}>{n}</Pick>;
}
