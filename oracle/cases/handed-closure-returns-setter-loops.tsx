// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #425: a closure handed to a component the analysis does not resolve
// returns the setter; the receiver calls what it gets back while it renders.
import { useState } from "react";

function Grid({ make }: any) {
  make()(Math.random());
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
      <T make={() => setN} />
      {n}
    </>
  );
}
