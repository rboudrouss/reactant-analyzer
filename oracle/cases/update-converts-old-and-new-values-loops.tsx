// oracle: react=loop
// oracle: default=tp
// #523: the postfix value is the converted old value, the prefix one the new.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y: any = "5";
    const old = y++;
    const now = ++y;
    if (old === 5 && now === 7) setN((c) => c + 1);
  });
  return <i>{n}</i>;
}
