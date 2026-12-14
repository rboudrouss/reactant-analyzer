// oracle: react=loop
// #296: a tag is called with the strings array, then each value: `opt` is 1.
import { useEffect, useState } from "react";

function useH(opt?: boolean) {
  const [n, setN] = useState(0);
  useEffect(() => {
    if (opt) setN((c) => c + 1);
  });
  return n;
}

function useT(strings: unknown, opt?: unknown) {
  return useH(!!opt);
}

export function App() {
  useT(1);
  return <i>{useT`x${1}`}</i>;
}
