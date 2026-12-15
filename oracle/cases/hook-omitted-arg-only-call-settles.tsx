// oracle: react=converges
// #296: the only call of `useH` omits `opt`, which is `undefined` there.
import { useEffect, useState } from "react";

function useH(opt?: boolean) {
  const [n, setN] = useState(0);
  useEffect(() => {
    if (opt) setN((c) => c + 1);
  });
  return n;
}

export function App() {
  return <i>{useH()}</i>;
}
