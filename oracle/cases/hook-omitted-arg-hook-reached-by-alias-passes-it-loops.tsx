// oracle: react=loop
// #296: `useOuter` is reached only through an alias, so its own call
// `useH(true)` is one no inlining expands.
import { useEffect, useState } from "react";

function useH(opt?: boolean) {
  const [n, setN] = useState(0);
  useEffect(() => {
    if (opt) setN((c) => c + 1);
  });
  return n;
}

function useOuter() {
  return useH(true);
}
const useAlias = useOuter;

export function App() {
  useH();
  return <i>{useAlias()}</i>;
}
