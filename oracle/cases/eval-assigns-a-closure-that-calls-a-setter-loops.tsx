// oracle: react=loop
// oracle: default=tp
// #501: `eval` replaces `f` with a function calling the setter, called after it.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let f = () => {};
    eval("f = () => setN((c) => c + 1)");
    f();
  });
  return <i>{n}</i>;
}
