// oracle: react=loop
// #296: a plain function calling the hook, whose call no inlining expands as a
// hook call, passes the argument `useH()` omits.
import { useEffect, useState } from "react";

function useH(opt?: boolean) {
  const [n, setN] = useState(0);
  useEffect(() => {
    if (opt) setN((c) => c + 1);
  });
  return n;
}

function renderX(o?: boolean) {
  return useH(o);
}

export function App() {
  useH();
  return <i>{renderX(true)}</i>;
}
