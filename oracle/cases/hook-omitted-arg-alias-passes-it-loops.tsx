// oracle: react=loop
// #296: `useH()` omits `opt`, but an alias the analysis does not inline passes
// it: the formal is what any call binds.
import { useEffect, useState } from "react";

function useH(opt?: boolean) {
  const [n, setN] = useState(0);
  useEffect(() => {
    if (opt) setN((c) => c + 1);
  });
  return n;
}

const useAlias = useH;

export function App() {
  useH();
  return <i>{useAlias(true)}</i>;
}
