// oracle: react=loop
// oracle: default=tp
// #521: the block's `setN` is a local function; the call after the block is
// the state's setter.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    {
      const setN = (x: number) => void x;
      setN(1);
    }
    setN((k) => k + 1);
  });
  return <i>{n}</i>;
}
