// oracle: react=loop
import { useEffect, useRef, useState } from "react";
const wrap = (f: () => void) => () => f();
export function App() {
  const [n, setN] = useState(0);
  const run = useRef(wrap(() => setN((x) => x + 1)));
  useEffect(() => {
    run.current();
  });
  return <div>{n}</div>;
}
