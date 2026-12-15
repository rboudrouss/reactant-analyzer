// oracle: react=loop
// `useOptimistic` runs its reducer during the render, so a setter there is a render write (#496).
import { useEffect, useOptimistic, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  const [o, add] = useOptimistic(0, (s: number, a: number) => { setN((c) => c + 1); return s + a; });
  useEffect(() => { add(1); }, []);
  return <i>{o}{n}</i>;
}
