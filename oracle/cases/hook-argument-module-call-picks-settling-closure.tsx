// oracle: react=converges
// oracle: default=tn
import { useEffect, useRef, useState } from "react";
const pick = (first: boolean, a: () => void, b: () => void) => {
  if (first) return a;
  return b;
};
export function App() {
  const [n, setN] = useState(0);
  const run = useRef(pick(true, () => {}, () => setN((x) => x + 1)));
  useEffect(() => {
    run.current();
  });
  return <div>{n}</div>;
}
