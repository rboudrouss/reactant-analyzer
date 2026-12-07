// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #425: a closure handed to a component the analysis does not resolve
// returns a closure it allocates, which calls the setter; the receiver calls
// it while it renders.
import { useState } from "react";

function Grid({ make }: any) {
  make()();
  return null;
}
function pick(): any {
  return Grid;
}
export function App() {
  const [n, setN] = useState(0);
  const T = pick();
  return (
    <>
      <T make={() => () => setN(n + 1)} />
      {n}
    </>
  );
}
