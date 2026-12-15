// oracle: react=converges
import { useEffect, useState } from "react";
let done = false;
const log = { m() {} };
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    if (done) return;
    done = true;
    log.m();
    setN(1);
  });
  return <i>{n}</i>;
}
