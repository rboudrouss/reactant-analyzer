// oracle: react=loop
// #296: the recursive call the inlining leaves unexpanded passes the argument
// the outer call omits.
import { useEffect, useState } from "react";

function useH(opt?: boolean) {
  const [n, setN] = useState(0);
  useEffect(() => {
    if (opt) setN((c) => c + 1);
  });
  return n;
}

function useR(opt?: boolean) {
  const n = useH(opt);
  if (!opt) useR(true);
  return n;
}

export function App() {
  return <i>{useR()}</i>;
}
