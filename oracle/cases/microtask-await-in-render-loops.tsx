// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #506: the rest of an async body after an `await` the render runs is a
// microtask.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  (async () => {
    await 0;
    setN(Math.random());
  })();
  return <i>{n}</i>;
}
