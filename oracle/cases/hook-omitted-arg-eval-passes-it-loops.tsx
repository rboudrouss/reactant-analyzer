// oracle: react=loop
// #296, #501: `useH()` omits `opt`, but a direct `eval` reads `useH` and the
// call of what it returns passes it: the eval is a read of the hook.
import { useEffect, useState } from "react";

function useH(opt?: boolean) {
  const [n, setN] = useState(0);
  useEffect(() => {
    if (opt) setN((c) => c + 1);
  });
  return n;
}

export function App() {
  useH();
  return <i>{eval("useH")(true)}</i>;
}
